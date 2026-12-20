use crate::feature::{AttributeValue, Feature, wkt_to_geometry};
use crate::model::BoundingBox;
use crate::xml_util::XmlNode;
use crate::{CoreError, CoreResult};
use geo::{BoundingRect, Contains, Intersects};
use geo_types::{Geometry, Rect};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    Like,
    ILike,
}

#[derive(Debug, Clone)]
pub enum Filter {
    True,
    False,
    And(Box<Filter>, Box<Filter>),
    Or(Box<Filter>, Box<Filter>),
    Not(Box<Filter>),
    Compare {
        property: String,
        op: BinaryOp,
        value: AttributeValue,
    },
    IsNull(String),
    IsNotNull(String),
    Between {
        property: String,
        low: AttributeValue,
        high: AttributeValue,
    },
    In {
        property: String,
        values: Vec<AttributeValue>,
    },
    Bbox {
        bbox: BoundingBox,
    },
    Spatial {
        pred: SpatialPred,
        wkt: String,
    },
    FeatureIds(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpatialPred {
    Intersects,
    Contains,
    Within,
    Disjoint,
}

pub fn evaluate_filter(filter: &Filter, feature: &Feature) -> bool {
    match filter {
        Filter::True => true,
        Filter::False => false,
        Filter::And(a, b) => evaluate_filter(a, feature) && evaluate_filter(b, feature),
        Filter::Or(a, b) => evaluate_filter(a, feature) || evaluate_filter(b, feature),
        Filter::Not(a) => !evaluate_filter(a, feature),
        Filter::IsNull(prop) => feature.get_property(prop).map(|v| v.is_null()).unwrap_or(true),
        Filter::IsNotNull(prop) => feature.get_property(prop).map(|v| !v.is_null()).unwrap_or(false),
        Filter::Compare { property, op, value } => {
            let Some(actual) = feature.get_property(property) else {
                return false;
            };
            compare_values(actual, *op, value)
        }
        Filter::Between { property, low, high } => {
            let Some(actual) = feature.get_property(property) else {
                return false;
            };
            compare_values(actual, BinaryOp::Gte, low) && compare_values(actual, BinaryOp::Lte, high)
        }
        Filter::In { property, values } => {
            let Some(actual) = feature.get_property(property) else {
                return false;
            };
            values.iter().any(|v| compare_values(actual, BinaryOp::Eq, v))
        }
        Filter::Bbox { bbox } => {
            let Some(geom) = &feature.geometry else {
                return false;
            };
            let Some(r) = geom.bounding_rect() else {
                return false;
            };
            let fbb = BoundingBox::new(r.min().x, r.min().y, r.max().x, r.max().y, &bbox.crs);
            if !fbb.intersects(bbox) {
                return false;
            }
            let rect: Rect<f64> = bbox.to_geo_rect();
            geom.intersects(&Geometry::Rect(rect))
        }
        Filter::Spatial { pred, wkt } => {
            let (Some(geom), Ok(other)) = (&feature.geometry, wkt_to_geometry(wkt)) else {
                return false;
            };
            match pred {
                SpatialPred::Intersects => geom.intersects(&other),
                SpatialPred::Contains => geom.contains(&other),
                SpatialPred::Within => other.contains(geom),
                SpatialPred::Disjoint => !geom.intersects(&other),
            }
        }
        Filter::FeatureIds(ids) => ids.iter().any(|id| {
            id == &feature.id || feature.id.ends_with(&format!(".{id}")) || id.ends_with(&format!(".{}", feature.id))
        }),
    }
}

fn compare_values(actual: &AttributeValue, op: BinaryOp, expected: &AttributeValue) -> bool {
    if matches!(op, BinaryOp::Like | BinaryOp::ILike) {
        let a = actual.as_string_lossy();
        let p = expected.as_string_lossy();
        return sql_like(&a, &p, matches!(op, BinaryOp::ILike));
    }
    if actual.is_null() || expected.is_null() {
        return false;
    }
    // Try numeric comparison when both look numeric
    if let (Some(an), Some(en)) = (
        match actual {
            AttributeValue::Int(_) | AttributeValue::Float(_) => actual.as_f64(),
            _ => None,
        },
        expected.as_f64(),
    ) {
        return match op {
            BinaryOp::Eq => (an - en).abs() < 1e-9,
            BinaryOp::Neq => (an - en).abs() >= 1e-9,
            BinaryOp::Lt => an < en,
            BinaryOp::Lte => an <= en,
            BinaryOp::Gt => an > en,
            BinaryOp::Gte => an >= en,
            _ => false,
        };
    }
    let a = actual.as_string_lossy();
    let e = expected.as_string_lossy();
    match op {
        BinaryOp::Eq => a == e,
        BinaryOp::Neq => a != e,
        BinaryOp::Lt => a < e,
        BinaryOp::Lte => a <= e,
        BinaryOp::Gt => a > e,
        BinaryOp::Gte => a >= e,
        _ => false,
    }
}

fn sql_like(text: &str, pattern: &str, case_insensitive: bool) -> bool {
    let t: Vec<char> = if case_insensitive {
        text.to_lowercase().chars().collect()
    } else {
        text.chars().collect()
    };
    let p: Vec<char> = if case_insensitive {
        pattern.to_lowercase().chars().collect()
    } else {
        pattern.chars().collect()
    };
    let (mut ti, mut pi) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '_' || p[pi] == '.' || p[pi] == t[ti]) && p[pi] != '%' && p[pi] != '*' {
            // Note: treat '%' and '*' as wildcard; '_' as single char (standard SQL LIKE)
            if p[pi] == '.' && t[ti] != '.' {
                if let Some(sp) = star_p {
                    pi = sp + 1;
                    star_t += 1;
                    ti = star_t;
                } else {
                    return false;
                }
            } else {
                ti += 1;
                pi += 1;
            }
        } else if pi < p.len() && (p[pi] == '%' || p[pi] == '*') {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && (p[pi] == '%' || p[pi] == '*') {
        pi += 1;
    }
    pi == p.len()
}

/// Safe SQL WHERE-clause compiler for PostGIS pushdown using positional parameters ($1, $2, ...).
pub fn to_postgis_where(
    filter: &Filter,
    geom_col: &str,
    valid_cols: &[String],
    params: &mut Vec<String>,
) -> Option<String> {
    let safe_col = |name: &str| -> Option<String> {
        valid_cols
            .iter()
            .find(|c| c.eq_ignore_ascii_case(name))
            .map(|c| format!("\"{}\"", c.replace('"', "")))
    };
    match filter {
        Filter::True => Some("TRUE".to_string()),
        Filter::False => Some("FALSE".to_string()),
        Filter::And(a, b) => Some(format!(
            "({} AND {})",
            to_postgis_where(a, geom_col, valid_cols, params)?,
            to_postgis_where(b, geom_col, valid_cols, params)?
        )),
        Filter::Or(a, b) => Some(format!(
            "({} OR {})",
            to_postgis_where(a, geom_col, valid_cols, params)?,
            to_postgis_where(b, geom_col, valid_cols, params)?
        )),
        Filter::Not(a) => Some(format!(
            "(NOT {})",
            to_postgis_where(a, geom_col, valid_cols, params)?
        )),
        Filter::IsNull(p) => Some(format!("{} IS NULL", safe_col(p)?)),
        Filter::IsNotNull(p) => Some(format!("{} IS NOT NULL", safe_col(p)?)),
        Filter::Compare { property, op, value } => {
            let col = safe_col(property)?;
            params.push(value.as_string_lossy());
            let idx = params.len();
            let op_sql = match op {
                BinaryOp::Eq => "=",
                BinaryOp::Neq => "<>",
                BinaryOp::Lt => "<",
                BinaryOp::Lte => "<=",
                BinaryOp::Gt => ">",
                BinaryOp::Gte => ">=",
                BinaryOp::Like => "LIKE",
                BinaryOp::ILike => "ILIKE",
            };
            match value {
                AttributeValue::Int(_) | AttributeValue::Float(_)
                    if !matches!(op, BinaryOp::Like | BinaryOp::ILike) =>
                {
                    Some(format!("{col}::float8 {op_sql} ${idx}::float8"))
                }
                _ => Some(format!("{col}::text {op_sql} ${idx}")),
            }
        }
        Filter::Bbox { bbox } => {
            let gcol = format!("\"{}\"", geom_col.replace('"', ""));
            Some(format!(
                "{gcol} && ST_MakeEnvelope({}, {}, {}, {}, ST_SRID({gcol}))",
                bbox.minx, bbox.miny, bbox.maxx, bbox.maxy
            ))
        }
        // Fallback: evaluate remaining complex filters in-memory
        _ => None,
    }
}

// --- CQL / ECQL Lexer & Recursive-Descent Parser ---

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(f64),
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    LParen,
    RParen,
    Comma,
    And,
    Or,
    Not,
    Like,
    ILike,
    Between,
    In,
    Is,
    Null,
    True,
    False,
}

fn tokenize(input: &str) -> CoreResult<Vec<Tok>> {
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '(' => { out.push(Tok::LParen); i += 1; }
            ')' => { out.push(Tok::RParen); i += 1; }
            ',' => { out.push(Tok::Comma); i += 1; }
            '=' => { out.push(Tok::Eq); i += 1; }
            '<' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    out.push(Tok::Lte); i += 2;
                } else if i + 1 < chars.len() && chars[i + 1] == '>' {
                    out.push(Tok::Neq); i += 2;
                } else {
                    out.push(Tok::Lt); i += 1;
                }
            }
            '>' => {
                if i + 1 < chars.len() && chars[i + 1] == '=' {
                    out.push(Tok::Gte); i += 2;
                } else {
                    out.push(Tok::Gt); i += 1;
                }
            }
            '!' if i + 1 < chars.len() && chars[i + 1] == '=' => {
                out.push(Tok::Neq); i += 2;
            }
            '\'' => {
                i += 1;
                let mut s = String::new();
                while i < chars.len() {
                    if chars[i] == '\'' {
                        if i + 1 < chars.len() && chars[i + 1] == '\'' {
                            s.push('\'');
                            i += 2;
                        } else {
                            i += 1;
                            break;
                        }
                    } else {
                        s.push(chars[i]);
                        i += 1;
                    }
                }
                out.push(Tok::Str(s));
            }
            '"' => {
                i += 1;
                let mut s = String::new();
                while i < chars.len() && chars[i] != '"' {
                    s.push(chars[i]);
                    i += 1;
                }
                if i < chars.len() { i += 1; }
                out.push(Tok::Ident(s));
            }
            d if d.is_ascii_digit() || (d == '-' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()) => {
                let start = i;
                if d == '-' { i += 1; }
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                let raw: String = chars[start..i].iter().collect();
                let n = raw.parse::<f64>().map_err(|_| CoreError::Filter(format!("Bad number: {raw}")))?;
                out.push(Tok::Num(n));
            }
            a if a.is_alphabetic() || a == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == ':' || chars[i] == '.') {
                    i += 1;
                }
                let word: String = chars[start..i].iter().collect();
                match word.to_uppercase().as_str() {
                    "AND" => out.push(Tok::And),
                    "OR" => out.push(Tok::Or),
                    "NOT" => out.push(Tok::Not),
                    "LIKE" => out.push(Tok::Like),
                    "ILIKE" => out.push(Tok::ILike),
                    "BETWEEN" => out.push(Tok::Between),
                    "IN" => out.push(Tok::In),
                    "IS" => out.push(Tok::Is),
                    "NULL" => out.push(Tok::Null),
                    "TRUE" => out.push(Tok::True),
                    "FALSE" => out.push(Tok::False),
                    _ => out.push(Tok::Ident(word)),
                }
            }
            other => return Err(CoreError::Filter(format!("Unexpected character '{other}'"))),
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() { self.pos += 1; }
        t
    }
    fn expect(&mut self, expected: Tok) -> CoreResult<()> {
        match self.next() {
            Some(t) if t == expected => Ok(()),
            other => Err(CoreError::Filter(format!("Expected {expected:?}, got {other:?}"))),
        }
    }
    fn parse_or(&mut self) -> CoreResult<Filter> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Some(Tok::Or)) {
            self.next();
            let right = self.parse_and()?;
            left = Filter::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_and(&mut self) -> CoreResult<Filter> {
        let mut left = self.parse_not()?;
        while matches!(self.peek(), Some(Tok::And)) {
            self.next();
            let right = self.parse_not()?;
            left = Filter::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }
    fn parse_not(&mut self) -> CoreResult<Filter> {
        if matches!(self.peek(), Some(Tok::Not)) {
            self.next();
            return Ok(Filter::Not(Box::new(self.parse_not()?)));
        }
        self.parse_primary()
    }
    fn parse_value(&mut self) -> CoreResult<AttributeValue> {
        match self.next() {
            Some(Tok::Str(s)) => Ok(AttributeValue::String(s)),
            Some(Tok::Num(n)) => {
                if n.fract() == 0.0 && n.abs() < 9e15 {
                    Ok(AttributeValue::Int(n as i64))
                } else {
                    Ok(AttributeValue::Float(n))
                }
            }
            Some(Tok::True) => Ok(AttributeValue::Bool(true)),
            Some(Tok::False) => Ok(AttributeValue::Bool(false)),
            Some(Tok::Null) => Ok(AttributeValue::Null),
            Some(Tok::Ident(s)) => Ok(AttributeValue::String(s)),
            other => Err(CoreError::Filter(format!("Expected literal value, got {other:?}"))),
        }
    }
    fn parse_primary(&mut self) -> CoreResult<Filter> {
        match self.peek().cloned() {
            Some(Tok::LParen) => {
                self.next();
                let inner = self.parse_or()?;
                self.expect(Tok::RParen)?;
                Ok(inner)
            }
            Some(Tok::True) => { self.next(); Ok(Filter::True) }
            Some(Tok::False) => { self.next(); Ok(Filter::False) }
            Some(Tok::Ident(name)) => {
                self.next();
                let up = name.to_uppercase();
                // Spatial / function predicates
                if matches!(self.peek(), Some(Tok::LParen)) {
                    self.next();
                    if up == "BBOX" {
                        let _geom_ident = self.next();
                        self.expect(Tok::Comma)?;
                        let minx = self.parse_value()?.as_f64().ok_or_else(|| CoreError::Filter("Bad minx".into()))?;
                        self.expect(Tok::Comma)?;
                        let miny = self.parse_value()?.as_f64().ok_or_else(|| CoreError::Filter("Bad miny".into()))?;
                        self.expect(Tok::Comma)?;
                        let maxx = self.parse_value()?.as_f64().ok_or_else(|| CoreError::Filter("Bad maxx".into()))?;
                        self.expect(Tok::Comma)?;
                        let maxy = self.parse_value()?.as_f64().ok_or_else(|| CoreError::Filter("Bad maxy".into()))?;
                        let mut crs = "EPSG:4326".to_string();
                        if matches!(self.peek(), Some(Tok::Comma)) {
                            self.next();
                            crs = self.parse_value()?.as_string_lossy();
                        }
                        self.expect(Tok::RParen)?;
                        return Ok(Filter::Bbox {
                            bbox: BoundingBox::new(minx, miny, maxx, maxy, crs),
                        });
                    } else if matches!(up.as_str(), "INTERSECTS" | "CONTAINS" | "WITHIN" | "DISJOINT") {
                        let _geom_ident = self.next();
                        self.expect(Tok::Comma)?;
                        // Collect WKT literal or remaining tokens up to ')'
                        let wkt = self.parse_value()?.as_string_lossy();
                        self.expect(Tok::RParen)?;
                        let pred = match up.as_str() {
                            "INTERSECTS" => SpatialPred::Intersects,
                            "CONTAINS" => SpatialPred::Contains,
                            "WITHIN" => SpatialPred::Within,
                            _ => SpatialPred::Disjoint,
                        };
                        return Ok(Filter::Spatial { pred, wkt });
                    }
                    return Err(CoreError::Filter(format!("Unsupported CQL function: {name}")));
                }

                // Property predicate
                match self.next() {
                    Some(Tok::Eq) => Ok(Filter::Compare { property: name, op: BinaryOp::Eq, value: self.parse_value()? }),
                    Some(Tok::Neq) => Ok(Filter::Compare { property: name, op: BinaryOp::Neq, value: self.parse_value()? }),
                    Some(Tok::Lt) => Ok(Filter::Compare { property: name, op: BinaryOp::Lt, value: self.parse_value()? }),
                    Some(Tok::Lte) => Ok(Filter::Compare { property: name, op: BinaryOp::Lte, value: self.parse_value()? }),
                    Some(Tok::Gt) => Ok(Filter::Compare { property: name, op: BinaryOp::Gt, value: self.parse_value()? }),
                    Some(Tok::Gte) => Ok(Filter::Compare { property: name, op: BinaryOp::Gte, value: self.parse_value()? }),
                    Some(Tok::Like) => Ok(Filter::Compare { property: name, op: BinaryOp::Like, value: self.parse_value()? }),
                    Some(Tok::ILike) => Ok(Filter::Compare { property: name, op: BinaryOp::ILike, value: self.parse_value()? }),
                    Some(Tok::Not) => match self.next() {
                        Some(Tok::Like) => Ok(Filter::Not(Box::new(Filter::Compare { property: name, op: BinaryOp::Like, value: self.parse_value()? }))),
                        Some(Tok::ILike) => Ok(Filter::Not(Box::new(Filter::Compare { property: name, op: BinaryOp::ILike, value: self.parse_value()? }))),
                        Some(Tok::In) => {
                            let vals = self.parse_in_list()?;
                            Ok(Filter::Not(Box::new(Filter::In { property: name, values: vals })))
                        }
                        other => Err(CoreError::Filter(format!("Unexpected token after NOT: {other:?}"))),
                    },
                    Some(Tok::Is) => {
                        if matches!(self.peek(), Some(Tok::Not)) {
                            self.next();
                            self.expect(Tok::Null)?;
                            Ok(Filter::IsNotNull(name))
                        } else {
                            self.expect(Tok::Null)?;
                            Ok(Filter::IsNull(name))
                        }
                    }
                    Some(Tok::Between) => {
                        let low = self.parse_value()?;
                        self.expect(Tok::And)?;
                        let high = self.parse_value()?;
                        Ok(Filter::Between { property: name, low, high })
                    }
                    Some(Tok::In) => {
                        let values = self.parse_in_list()?;
                        Ok(Filter::In { property: name, values })
                    }
                    other => Err(CoreError::Filter(format!("Expected operator after '{name}', got {other:?}"))),
                }
            }
            other => Err(CoreError::Filter(format!("Unexpected token: {other:?}"))),
        }
    }

    fn parse_in_list(&mut self) -> CoreResult<Vec<AttributeValue>> {
        self.expect(Tok::LParen)?;
        let mut values = Vec::new();
        if !matches!(self.peek(), Some(Tok::RParen)) {
            loop {
                values.push(self.parse_value()?);
                if matches!(self.peek(), Some(Tok::Comma)) {
                    self.next();
                } else {
                    break;
                }
            }
        }
        self.expect(Tok::RParen)?;
        Ok(values)
    }
}

pub fn parse_cql(input: &str) -> CoreResult<Filter> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("INCLUDE") {
        return Ok(Filter::True);
    }
    if trimmed.eq_ignore_ascii_case("EXCLUDE") {
        return Ok(Filter::False);
    }
    let toks = tokenize(trimmed)?;
    let mut p = Parser { toks, pos: 0 };
    let f = p.parse_or()?;
    Ok(f)
}

/// Parses OGC Filter Encoding XML (1.0 / 1.1 / 2.0) used in SLD Rules & WFS GET/POST.
pub fn parse_ogc_xml_filter(node: &XmlNode) -> Filter {
    match node.local_name() {
        "Filter" => {
            if let Some(child) = node.children.first() {
                parse_ogc_xml_filter(child)
            } else {
                Filter::True
            }
        }
        "And" => {
            let mut it = node.children.iter().map(parse_ogc_xml_filter);
            let first = it.next().unwrap_or(Filter::True);
            it.fold(first, |acc, next| Filter::And(Box::new(acc), Box::new(next)))
        }
        "Or" => {
            let mut it = node.children.iter().map(parse_ogc_xml_filter);
            let first = it.next().unwrap_or(Filter::False);
            it.fold(first, |acc, next| Filter::Or(Box::new(acc), Box::new(next)))
        }
        "Not" => node
            .children
            .first()
            .map(|c| Filter::Not(Box::new(parse_ogc_xml_filter(c))))
            .unwrap_or(Filter::True),
        "PropertyIsEqualTo" | "PropertyIsNotEqualTo" | "PropertyIsLessThan"
        | "PropertyIsLessThanOrEqualTo" | "PropertyIsGreaterThan"
        | "PropertyIsGreaterThanOrEqualTo" | "PropertyIsLike" => {
            let prop = node
                .child("PropertyName")
                .or_else(|| node.child("ValueReference"))
                .map(|c| c.text.trim().to_string())
                .unwrap_or_default();
            let lit = node
                .child("Literal")
                .map(|c| parse_literal(&c.text))
                .unwrap_or(AttributeValue::Null);
            let op = match node.local_name() {
                "PropertyIsEqualTo" => BinaryOp::Eq,
                "PropertyIsNotEqualTo" => BinaryOp::Neq,
                "PropertyIsLessThan" => BinaryOp::Lt,
                "PropertyIsLessThanOrEqualTo" => BinaryOp::Lte,
                "PropertyIsGreaterThan" => BinaryOp::Gt,
                "PropertyIsGreaterThanOrEqualTo" => BinaryOp::Gte,
                _ => {
                    let ci = node
                        .attr("matchCase")
                        .map(|v| v.eq_ignore_ascii_case("false"))
                        .unwrap_or(false);
                    if ci { BinaryOp::ILike } else { BinaryOp::Like }
                }
            };
            Filter::Compare { property: prop, op, value: lit }
        }
        "PropertyIsBetween" => {
            let prop = node
                .child("PropertyName")
                .or_else(|| node.child("ValueReference"))
                .map(|c| c.text.trim().to_string())
                .unwrap_or_default();
            let low = node
                .child("LowerBoundary")
                .and_then(|n| n.child_text("Literal"))
                .map(parse_literal)
                .unwrap_or(AttributeValue::Null);
            let high = node
                .child("UpperBoundary")
                .and_then(|n| n.child_text("Literal"))
                .map(parse_literal)
                .unwrap_or(AttributeValue::Null);
            Filter::Between { property: prop, low, high }
        }
        "PropertyIsNull" => {
            let prop = node
                .child("PropertyName")
                .or_else(|| node.child("ValueReference"))
                .map(|c| c.text.trim().to_string())
                .unwrap_or_default();
            Filter::IsNull(prop)
        }
        "BBOX" => {
            if let Some(env) = node.child("Envelope").or_else(|| node.child("Box")) {
                let crs = env.attr("srsName").unwrap_or("EPSG:4326").to_string();
                let lc: Vec<f64> = env
                    .child_text("lowerCorner")
                    .unwrap_or("")
                    .split_whitespace()
                    .filter_map(|s| s.parse().ok())
                    .collect();
                let uc: Vec<f64> = env
                    .child_text("upperCorner")
                    .unwrap_or("")
                    .split_whitespace()
                    .filter_map(|s| s.parse().ok())
                    .collect();
                if lc.len() >= 2 && uc.len() >= 2 {
                    return Filter::Bbox {
                        bbox: BoundingBox::new(lc[0], lc[1], uc[0], uc[1], crs),
                    };
                }
            }
            Filter::True
        }
        "FeatureId" | "ResourceId" => {
            let id = node
                .attr("fid")
                .or_else(|| node.attr("rid"))
                .unwrap_or("")
                .to_string();
            Filter::FeatureIds(vec![id])
        }
        _ => Filter::True,
    }
}

fn parse_literal(s: &str) -> AttributeValue {
    let t = s.trim();
    if let Ok(i) = t.parse::<i64>() {
        AttributeValue::Int(i)
    } else if let Ok(f) = t.parse::<f64>() {
        AttributeValue::Float(f)
    } else if t.eq_ignore_ascii_case("true") {
        AttributeValue::Bool(true)
    } else if t.eq_ignore_ascii_case("false") {
        AttributeValue::Bool(false)
    } else {
        AttributeValue::String(t.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn sample_feature() -> Feature {
        let mut props = BTreeMap::new();
        props.insert("STATE_NAME".into(), AttributeValue::String("Texas".into()));
        props.insert("PERSONS".into(), AttributeValue::Int(16_986_510));
        props.insert("LAND_KM".into(), AttributeValue::Float(678_051.0));
        let geom = wkt_to_geometry("POLYGON((-100 30, -95 30, -95 35, -100 35, -100 30))").unwrap();
        Feature::new("states.1", Some(geom), props)
    }

    #[test]
    fn test_cql_parsing_and_eval() {
        let f = sample_feature();
        assert!(evaluate_filter(&parse_cql("STATE_NAME = 'Texas'").unwrap(), &f));
        assert!(evaluate_filter(&parse_cql("PERSONS > 10000000 AND STATE_NAME ILIKE 'tex%'").unwrap(), &f));
        assert!(!evaluate_filter(&parse_cql("PERSONS BETWEEN 100 AND 500").unwrap(), &f));
        assert!(evaluate_filter(&parse_cql("STATE_NAME IN ('California', 'Texas')").unwrap(), &f));
        assert!(evaluate_filter(&parse_cql("BBOX(the_geom, -98, 31, -96, 33)").unwrap(), &f));
        assert!(!evaluate_filter(&parse_cql("BBOX(the_geom, 10, 10, 20, 20)").unwrap(), &f));
    }

    #[test]
    fn test_ogc_xml_filter() {
        let xml = r#"<ogc:Filter xmlns:ogc="http://www.opengis.net/ogc">
          <ogc:And>
            <ogc:PropertyIsGreaterThanOrEqualTo>
              <ogc:PropertyName>PERSONS</ogc:PropertyName>
              <ogc:Literal>4000000</ogc:Literal>
            </ogc:PropertyIsGreaterThanOrEqualTo>
            <ogc:PropertyIsEqualTo>
              <ogc:PropertyName>STATE_NAME</ogc:PropertyName>
              <ogc:Literal>Texas</ogc:Literal>
            </ogc:PropertyIsEqualTo>
          </ogc:And>
        </ogc:Filter>"#;
        let node = XmlNode::parse(xml).unwrap();
        let filter = parse_ogc_xml_filter(&node);
        assert!(evaluate_filter(&filter, &sample_feature()));
    }
}
