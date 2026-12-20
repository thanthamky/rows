use crate::wkb::{decode_wkb, encode_ewkb};
use crate::{QueryOptions, StoreError, StoreResult, VectorDataStore};
use async_trait::async_trait;
use dashmap::DashMap;
use geo_types::Geometry;
use rgs_core::{
    evaluate_filter, to_postgis_where, AttributeDef, AttributeKind, AttributeValue,
    BoundingBox, CrsRegistry, Feature, FeatureCollection, FeatureSchema, Filter,
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions, PgRow, PgSslMode};
use sqlx::{Column, PgPool, Row, TypeInfo};
use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

pub struct PostgisDataStore {
    pool: PgPool,
    schema: String,
    crs: Arc<CrsRegistry>,
    schema_cache: DashMap<String, Arc<FeatureSchema>>,
}

impl PostgisDataStore {
    pub async fn connect(
        params: &BTreeMap<String, String>,
        crs: Arc<CrsRegistry>,
    ) -> StoreResult<Self> {
        let host = params.get("host").map(|s| s.as_str()).unwrap_or("localhost");
        let port: u16 = params
            .get("port")
            .and_then(|s| s.parse().ok())
            .unwrap_or(5432);
        let database = params
            .get("database")
            .map(|s| s.as_str())
            .unwrap_or("postgres");
        let user = params.get("user").map(|s| s.as_str()).unwrap_or("postgres");
        let password = params
            .get("passwd")
            .or_else(|| params.get("password"))
            .map(|s| s.as_str())
            .unwrap_or("");
        let schema = params
            .get("schema")
            .map(|s| s.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("public")
            .to_string();
        let max_conns: u32 = params
            .get("max connections")
            .or_else(|| params.get("max_connections"))
            .and_then(|s| s.parse().ok())
            .unwrap_or(24)
            .clamp(1, 100);
        let ssl_mode = params
            .get("SSL mode")
            .or_else(|| params.get("sslmode"))
            .and_then(|s| PgSslMode::from_str(&s.to_lowercase()).ok())
            .unwrap_or(PgSslMode::Prefer);

        let opts = PgConnectOptions::new()
            .host(host)
            .port(port)
            .database(database)
            .username(user)
            .password(password)
            .ssl_mode(ssl_mode);

        let pool = PgPoolOptions::new()
            .max_connections(max_conns)
            .min_connections(2.min(max_conns))
            .acquire_timeout(Duration::from_secs(10))
            .connect_with(opts)
            .await
            .map_err(|e| StoreError::Connection(format!("PostGIS connect failed ({host}:{port}/{database}): {e}")))?;

        Ok(Self {
            pool,
            schema,
            crs,
            schema_cache: DashMap::new(),
        })
    }

    async fn describe_cached(&self, layer: &str) -> StoreResult<Arc<FeatureSchema>> {
        if let Some(hit) = self.schema_cache.get(layer) {
            return Ok(hit.value().clone());
        }
        let s = Arc::new(self.describe_uncached(layer).await?);
        self.schema_cache.insert(layer.to_string(), s.clone());
        Ok(s)
    }

    async fn describe_uncached(&self, layer: &str) -> StoreResult<FeatureSchema> {
        let (geom_col, srid, geom_type) = self.layer_geom_meta(layer).await?;
        let pk_col = self.primary_key_col(layer).await;
        let rows: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT column_name, udt_name, is_nullable
             FROM information_schema.columns
             WHERE table_schema = $1 AND table_name = $2
             ORDER BY ordinal_position",
        )
        .bind(&self.schema)
        .bind(layer)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| StoreError::Query(e.to_string()))?;

        let attributes = rows
            .into_iter()
            .filter(|(c, _, _)| c != &geom_col)
            .map(|(name, udt, nullable)| AttributeDef {
                name,
                kind: pg_type_to_kind(&udt),
                nullable: nullable.eq_ignore_ascii_case("YES"),
            })
            .collect();

        Ok(FeatureSchema {
            name: layer.to_string(),
            geometry_column: geom_col,
            geometry_type: geom_type,
            crs: if srid > 0 { format!("EPSG:{srid}") } else { "EPSG:4326".to_string() },
            attributes,
            primary_key: pk_col,
        })
    }

    async fn layer_geom_meta(&self, table: &str) -> StoreResult<(String, i32, String)> {
        let row: Option<(String, i32, String)> = sqlx::query_as(
            "SELECT f_geometry_column, srid, type
             FROM geometry_columns
             WHERE f_table_schema = $1 AND f_table_name = $2
             LIMIT 1",
        )
        .bind(&self.schema)
        .bind(table)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| StoreError::Query(e.to_string()))?;

        row.ok_or_else(|| {
            StoreError::NotFound(format!(
                "PostGIS geometry table '{}.{}' not found in geometry_columns",
                self.schema, table
            ))
        })
    }

    async fn primary_key_col(&self, table: &str) -> Option<String> {
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT a.attname
             FROM pg_index i
             JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey)
             WHERE i.indrelid = format('%I.%I', $1, $2)::regclass AND i.indisprimary
             LIMIT 1",
        )
        .bind(&self.schema)
        .bind(table)
        .fetch_optional(&self.pool)
        .await
        .ok()?;
        row.map(|r| r.0)
    }
}

fn cast_placeholder(idx: usize, kind: AttributeKind) -> String {
    match kind {
        AttributeKind::Integer => format!("NULLIF(${idx}, '')::int4"),
        AttributeKind::Long => format!("NULLIF(${idx}, '')::int8"),
        AttributeKind::Double => format!("NULLIF(${idx}, '')::float8"),
        AttributeKind::Boolean => format!("NULLIF(${idx}, '')::bool"),
        AttributeKind::Date => format!("NULLIF(${idx}, '')::date"),
        AttributeKind::DateTime => format!("NULLIF(${idx}, '')::timestamptz"),
        AttributeKind::Json => format!("NULLIF(${idx}, '')::jsonb"),
        _ => format!("${idx}"),
    }
}

fn quote_ident(id: &str) -> String {
    format!("\"{}\"", id.replace('"', "\"\""))
}

fn pg_type_to_kind(type_name: &str) -> AttributeKind {
    match type_name.to_uppercase().as_str() {
        "INT2" | "INT4" | "INTEGER" | "SMALLINT" | "SERIAL" => AttributeKind::Integer,
        "INT8" | "BIGINT" | "BIGSERIAL" => AttributeKind::Long,
        "FLOAT4" | "FLOAT8" | "NUMERIC" | "DECIMAL" | "REAL" | "DOUBLE PRECISION" => AttributeKind::Double,
        "BOOL" | "BOOLEAN" => AttributeKind::Boolean,
        "DATE" => AttributeKind::Date,
        "TIMESTAMP" | "TIMESTAMPTZ" => AttributeKind::DateTime,
        "JSON" | "JSONB" => AttributeKind::Json,
        _ => AttributeKind::String,
    }
}

fn extract_pg_attr(row: &PgRow, idx: usize) -> AttributeValue {
    let tname = row.column(idx).type_info().name().to_uppercase();
    match tname.as_str() {
        "BOOL" => row.try_get::<Option<bool>, _>(idx).ok().flatten().map(AttributeValue::Bool).unwrap_or(AttributeValue::Null),
        "INT2" => row.try_get::<Option<i16>, _>(idx).ok().flatten().map(|v| AttributeValue::Int(v as i64)).unwrap_or(AttributeValue::Null),
        "INT4" => row.try_get::<Option<i32>, _>(idx).ok().flatten().map(|v| AttributeValue::Int(v as i64)).unwrap_or(AttributeValue::Null),
        "INT8" => row.try_get::<Option<i64>, _>(idx).ok().flatten().map(AttributeValue::Int).unwrap_or(AttributeValue::Null),
        "FLOAT4" => row.try_get::<Option<f32>, _>(idx).ok().flatten().map(|v| AttributeValue::Float(v as f64)).unwrap_or(AttributeValue::Null),
        "FLOAT8" => row.try_get::<Option<f64>, _>(idx).ok().flatten().map(AttributeValue::Float).unwrap_or(AttributeValue::Null),
        "JSON" | "JSONB" => row.try_get::<Option<serde_json::Value>, _>(idx).ok().flatten().map(AttributeValue::Json).unwrap_or(AttributeValue::Null),
        _ => row.try_get::<Option<String>, _>(idx).ok().flatten().map(AttributeValue::String).unwrap_or(AttributeValue::Null),
    }
}

#[async_trait]
impl VectorDataStore for PostgisDataStore {
    async fn list_layers(&self) -> StoreResult<Vec<String>> {
        let rows: Vec<(String,)> = sqlx::query_as(
            "SELECT f_table_name FROM geometry_columns WHERE f_table_schema = $1 ORDER BY f_table_name",
        )
        .bind(&self.schema)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| StoreError::Query(e.to_string()))?;
        Ok(rows.into_iter().map(|r| r.0).collect())
    }

    async fn describe(&self, layer: &str) -> StoreResult<FeatureSchema> {
        Ok((*self.describe_cached(layer).await?).clone())
    }

    async fn bounds(&self, layer: &str) -> StoreResult<BoundingBox> {
        let (geom_col, srid, _) = self.layer_geom_meta(layer).await?;
        let sql = format!(
            "SELECT ST_XMin(e)::float8, ST_YMin(e)::float8, ST_XMax(e)::float8, ST_YMax(e)::float8
             FROM (SELECT ST_Extent({}) AS e FROM {}.{}) sub",
            quote_ident(&geom_col),
            quote_ident(&self.schema),
            quote_ident(layer)
        );
        let row: Option<(Option<f64>, Option<f64>, Option<f64>, Option<f64>)> = sqlx::query_as(&sql)
            .fetch_optional(&self.pool)
            .await
            .map_err(|e| StoreError::Query(e.to_string()))?;
        let crs = if srid > 0 { format!("EPSG:{srid}") } else { "EPSG:4326".to_string() };
        if let Some((Some(minx), Some(miny), Some(maxx), Some(maxy))) = row {
            Ok(BoundingBox::new(minx, miny, maxx, maxy, crs))
        } else {
            Ok(BoundingBox::new(-180.0, -90.0, 180.0, 90.0, crs))
        }
    }

    async fn query(&self, layer: &str, opts: &QueryOptions) -> StoreResult<FeatureCollection> {
        let base_schema = self.describe_cached(layer).await?;
        let native_crs = base_schema.crs.clone();
        let mut schema = (*base_schema).clone();
        let geom_col = schema.geometry_column.clone();
        let pk_col = schema.primary_key.clone();
        let valid_cols: Vec<String> = schema.attributes.iter().map(|a| a.name.clone()).collect();

        let target_srid = opts
            .target_crs
            .as_deref()
            .map(CrsRegistry::normalize_code)
            .and_then(|c| c.strip_prefix("EPSG:").and_then(|d| d.parse::<i32>().ok()));

        let geom_expr = match target_srid {
            Some(srid) if format!("EPSG:{srid}") != schema.crs => {
                schema.crs = format!("EPSG:{srid}");
                format!("ST_AsEWKB(ST_Transform({}, {srid})) AS \"__rgs_geom\"", quote_ident(&geom_col))
            }
            _ => format!("ST_AsEWKB({}) AS \"__rgs_geom\"", quote_ident(&geom_col)),
        };

        let attr_select = if valid_cols.is_empty() {
            String::new()
        } else {
            let mut parts: Vec<String> = Vec::new();
            for c in &valid_cols {
                // Cast NUMERIC/DATE/TIMESTAMP to text cleanly so runtime decode never fails
                let kind = schema.attributes.iter().find(|a| &a.name == c).map(|a| a.kind);
                match kind {
                    Some(AttributeKind::Double) => parts.push(format!("{}::float8 AS {}", quote_ident(c), quote_ident(c))),
                    Some(AttributeKind::Date | AttributeKind::DateTime) => {
                        parts.push(format!("{}::text AS {}", quote_ident(c), quote_ident(c)))
                    }
                    _ => parts.push(quote_ident(c)),
                }
            }
            format!(", {}", parts.join(", "))
        };

        let mut where_parts = Vec::new();
        let mut params: Vec<String> = Vec::new();
        let mut post_filter: Option<Filter> = None;

        if let Some(bb) = &opts.bbox {
            let native_bb = self
                .crs
                .transform_bbox(bb, &native_crs)
                .unwrap_or_else(|_| bb.clone());
            where_parts.push(format!(
                "{} && ST_MakeEnvelope({}, {}, {}, {}, ST_SRID({}))",
                quote_ident(&geom_col),
                native_bb.minx,
                native_bb.miny,
                native_bb.maxx,
                native_bb.maxy,
                quote_ident(&geom_col),
            ));
        }

        if let Some(f) = &opts.filter {
            let mut tmp_params = params.clone();
            if let Some(sql_w) = to_postgis_where(f, &geom_col, &valid_cols, &mut tmp_params) {
                params = tmp_params;
                where_parts.push(sql_w);
            } else {
                post_filter = Some(f.clone());
            }
        }

        let where_clause = if where_parts.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", where_parts.join(" AND "))
        };

        let order_clause = if let Some((sc, asc)) = &opts.sort_by {
            if let Some(col) = valid_cols.iter().find(|c| c.eq_ignore_ascii_case(sc)) {
                format!(" ORDER BY {} {}", quote_ident(col), if *asc { "ASC" } else { "DESC" })
            } else {
                String::new()
            }
        } else if let Some(pk) = &pk_col {
            format!(" ORDER BY {} ASC", quote_ident(pk))
        } else {
            String::new()
        };

        let limit_offset = if post_filter.is_none() {
            let mut s = String::new();
            if let Some(lim) = opts.max_features {
                s.push_str(&format!(" LIMIT {lim}"));
            }
            if opts.start_index > 0 {
                s.push_str(&format!(" OFFSET {}", opts.start_index));
            }
            s
        } else {
            String::new()
        };

        let sql = format!(
            "SELECT {geom_expr}{attr_select} FROM {}.{}{where_clause}{order_clause}{limit_offset}",
            quote_ident(&self.schema),
            quote_ident(layer)
        );
        let mut q = sqlx::query(&sql);
        for p in &params {
            q = q.bind(p);
        }
        let rows = q
            .fetch_all(&self.pool)
            .await
            .map_err(|e| StoreError::Query(format!("PostGIS query failed: {e}")))?;

        let mut features = Vec::with_capacity(rows.len());
        for (i, row) in rows.iter().enumerate() {
            let wkb: Option<Vec<u8>> = row.try_get(0).ok().flatten();
            let geom = wkb.and_then(|b| decode_wkb(&b).ok().map(|(g, _)| g));
            let mut props = BTreeMap::new();
            let mut fid = format!("{layer}.{}", i + 1 + opts.start_index);
            for (ci, col) in valid_cols.iter().enumerate() {
                let val = extract_pg_attr(row, ci + 1);
                if pk_col.as_deref() == Some(col.as_str()) && !val.is_null() {
                    fid = format!("{layer}.{}", val.as_string_lossy());
                }
                props.insert(col.clone(), val);
            }
            features.push(Feature::new(fid, geom, props));
        }

        if let Some(pf) = post_filter {
            features.retain(|f| evaluate_filter(&pf, f));
            if opts.start_index > 0 {
                if opts.start_index >= features.len() {
                    features.clear();
                } else {
                    features = features.split_off(opts.start_index);
                }
            }
            if let Some(lim) = opts.max_features {
                features.truncate(lim);
            }
        }

        if let Some(pn) = &opts.property_names {
            if !pn.is_empty() {
                let lower: Vec<String> = pn.iter().map(|s| s.to_lowercase()).collect();
                for f in &mut features {
                    f.properties.retain(|k, _| lower.iter().any(|p| p == &k.to_lowercase()));
                }
            }
        }

        let mut bbox: Option<BoundingBox> = None;
        for f in &features {
            if let Some(fb) = f.bbox(&schema.crs) {
                bbox = Some(match bbox {
                    Some(a) => a.union(&fb),
                    None => fb,
                });
            }
        }

        Ok(FeatureCollection {
            total_matched: Some(features.len()),
            schema,
            features,
            bbox,
        })
    }

    async fn insert(&self, layer: &str, features: Vec<Feature>) -> StoreResult<Vec<String>> {
        let (geom_col, srid, _) = self.layer_geom_meta(layer).await?;
        let pk_col = self.primary_key_col(layer).await;
        let schema = self.describe(layer).await?;
        let mut inserted_ids = Vec::new();

        for feat in features {
            let mut cols = Vec::new();
            let mut placeholders = Vec::new();
            let mut binds: Vec<String> = Vec::new();
            let ewkb = feat.geometry.as_ref().map(|g| encode_ewkb(g, srid.max(4326)));

            let mut idx = 1usize;
            if ewkb.is_some() {
                cols.push(quote_ident(&geom_col));
                placeholders.push(format!("ST_GeomFromEWKB(${idx})"));
                idx += 1;
            }
            for (k, v) in &feat.properties {
                if let Some(attr_def) = schema.attributes.iter().find(|c| c.name.eq_ignore_ascii_case(k)) {
                    let col = &attr_def.name;
                    if pk_col.as_deref() == Some(col.as_str()) && v.is_null() {
                        continue;
                    }
                    cols.push(quote_ident(col));
                    placeholders.push(cast_placeholder(idx, attr_def.kind));
                    binds.push(v.as_string_lossy());
                    idx += 1;
                }
            }
            let returning = pk_col
                .as_deref()
                .map(|pk| format!(" RETURNING {}::text", quote_ident(pk)))
                .unwrap_or_default();
            let sql = format!(
                "INSERT INTO {}.{} ({}) VALUES ({}){returning}",
                quote_ident(&self.schema),
                quote_ident(layer),
                cols.join(", "),
                placeholders.join(", "),
            );
            let mut q = sqlx::query(&sql);
            if let Some(b) = ewkb {
                q = q.bind(b);
            }
            for b in &binds {
                q = q.bind(b);
            }
            if let Some(pk) = &pk_col {
                let row = q.fetch_one(&self.pool).await.map_err(|e| StoreError::Query(format!("PostGIS insert failed: {e}")))?;
                let id_str: String = row.try_get(0).unwrap_or_else(|_| "new".into());
                let _ = pk;
                inserted_ids.push(format!("{layer}.{id_str}"));
            } else {
                q.execute(&self.pool).await.map_err(|e| StoreError::Query(format!("PostGIS insert failed: {e}")))?;
                inserted_ids.push(format!("{layer}.inserted"));
            }
        }
        Ok(inserted_ids)
    }

    async fn update(
        &self,
        layer: &str,
        filter: &Filter,
        props: &BTreeMap<String, AttributeValue>,
        geom: Option<Geometry<f64>>,
    ) -> StoreResult<usize> {
        let (geom_col, srid, _) = self.layer_geom_meta(layer).await?;
        let pk_col = self.primary_key_col(layer).await.ok_or_else(|| {
            StoreError::Query("PostGIS table needs a primary key for WFS-T Update".into())
        })?;
        // Resolve matching PKs safely via query
        let fc = self
            .query(
                layer,
                &QueryOptions {
                    filter: Some(filter.clone()),
                    ..Default::default()
                },
            )
            .await?;
        let schema = self.describe(layer).await?;
        let mut updated = 0usize;

        for f in fc.features {
            let pk_val = f.id.rsplit_once('.').map(|(_, v)| v).unwrap_or(&f.id);
            let mut sets = Vec::new();
            let mut binds: Vec<String> = Vec::new();
            let mut idx = 1usize;
            let ewkb = geom.as_ref().map(|g| encode_ewkb(g, srid.max(4326)));
            if ewkb.is_some() {
                sets.push(format!("{} = ST_GeomFromEWKB(${idx})", quote_ident(&geom_col)));
                idx += 1;
            }
            for (k, v) in props {
                if let Some(attr_def) = schema.attributes.iter().find(|c| c.name.eq_ignore_ascii_case(k)) {
                    sets.push(format!("{} = {}", quote_ident(&attr_def.name), cast_placeholder(idx, attr_def.kind)));
                    binds.push(v.as_string_lossy());
                    idx += 1;
                }
            }
            if sets.is_empty() {
                continue;
            }
            let sql = format!(
                "UPDATE {}.{} SET {} WHERE {}::text = ${idx}",
                quote_ident(&self.schema),
                quote_ident(layer),
                sets.join(", "),
                quote_ident(&pk_col),
            );
            let mut q = sqlx::query(&sql);
            if let Some(b) = ewkb {
                q = q.bind(b);
            }
            for b in &binds {
                q = q.bind(b);
            }
            q = q.bind(pk_val);
            let res = q.execute(&self.pool).await.map_err(|e| StoreError::Query(format!("PostGIS update failed: {e}")))?;
            updated += res.rows_affected() as usize;
        }
        Ok(updated)
    }

    async fn delete(&self, layer: &str, filter: &Filter) -> StoreResult<usize> {
        let pk_col = self.primary_key_col(layer).await.ok_or_else(|| {
            StoreError::Query("PostGIS table needs a primary key for WFS-T Delete".into())
        })?;
        let fc = self
            .query(
                layer,
                &QueryOptions {
                    filter: Some(filter.clone()),
                    ..Default::default()
                },
            )
            .await?;
        let mut deleted = 0usize;
        for f in fc.features {
            let pk_val = f.id.rsplit_once('.').map(|(_, v)| v).unwrap_or(&f.id);
            let sql = format!(
                "DELETE FROM {}.{} WHERE {}::text = $1",
                quote_ident(&self.schema),
                quote_ident(layer),
                quote_ident(&pk_col),
            );
            let res = sqlx::query(&sql)
                .bind(pk_val)
                .execute(&self.pool)
                .await
                .map_err(|e| StoreError::Query(format!("PostGIS delete failed: {e}")))?;
            deleted += res.rows_affected() as usize;
        }
        Ok(deleted)
    }

    fn store_kind(&self) -> &'static str {
        "PostGIS"
    }
}
