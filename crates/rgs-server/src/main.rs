use rgs_core::{Catalog, CrsRegistry, LogBuffer, RequestStats};
use rgs_gwc::GwcManager;
use rgs_ows::AppServices;
use rgs_security::SecurityManager;
use rgs_server::build_app;
use rgs_store::StoreManager;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::{info, warn};

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,rgs=debug,tower_http=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let data_dir = PathBuf::from(env_or("GEOSERVER_DATA_DIR", "./data_dir"));
    let cache_dir = PathBuf::from(env_or("GEOSERVER_CACHE_DIR", "./gwc_cache"));
    let host = env_or("GEOSERVER_HOST", "0.0.0.0");
    let port: u16 = env_or("GEOSERVER_PORT", "8080").parse().unwrap_or(8080);
    let context_path = {
        let raw = std::env::var("APP_CONTEXT_PATH")
            .ok()
            .or_else(|| std::env::var("GEOSERVER_CONTEXT_PATH").ok())
            .unwrap_or_default();
        let trimmed = raw.trim().trim_matches('/');
        if trimmed.is_empty() { String::new() } else { format!("/{trimmed}") }
    };
    let proxy_base_env = std::env::var("PROXY_BASE_URL").ok().filter(|s| !s.trim().is_empty());
    let admin_user = env_or("GEOSERVER_ADMIN_USER", "admin");
    let admin_password = env_or("GEOSERVER_ADMIN_PASSWORD", "geoserver");

    info!("Starting ROWS (Rust OGC Web Service) v{}", env!("CARGO_PKG_VERSION"));
    info!("Data directory: {}", data_dir.display());
    info!("GWC cache directory: {}", cache_dir.display());
    match rgs_store::gdal_fallback::gdal_version() {
        Some(v) => info!("GDAL/OGR fallback available: {v}"),
        None => warn!("GDAL/OGR CLI not found — using pure GeoRust stack"),
    }

    let crs = Arc::new(CrsRegistry::new());
    let catalog = Arc::new(Catalog::load_or_init(&data_dir)?);
    if let Some(pbu) = proxy_base_env {
        catalog.write(|d| {
            d.global.proxy_base_url = Some(pbu.trim_end_matches('/').to_string());
        });
    }
    let security = Arc::new(SecurityManager::load_or_init(&data_dir, &admin_user, &admin_password)?);
    let stores = Arc::new(StoreManager::new(catalog.clone(), crs.clone()));
    let logs = Arc::new(LogBuffer::new(2000));
    let stats = Arc::new(RequestStats::new());

    logs.push("INFO", "server", format!("Loaded catalog from {}", data_dir.display()));
    let (ws_n, ds_n, cs_n, l_n, lg_n, s_n) = catalog.read(|d| {
        (d.workspaces.len(), d.data_stores.len(), d.coverage_stores.len(), d.layers.len(), d.layer_groups.len(), d.styles.len())
    });
    info!("Catalog loaded: {ws_n} workspaces, {ds_n} datastores, {cs_n} coveragestores, {l_n} layers, {lg_n} groups, {s_n} styles");

    let svc = Arc::new(AppServices::new(
        catalog,
        security,
        stores,
        crs,
        logs,
        stats,
        cache_dir,
        context_path.clone(),
    ));
    svc.audit.record(
        "system",
        "System",
        "Started",
        "ROWS",
        format!("{ws_n} workspaces, {} stores, {l_n} layers, {lg_n} groups, {s_n} styles", ds_n + cs_n),
    );
    let gwc = Arc::new(GwcManager::new(svc.clone()));

    // Spawn lightweight shared-data_dir sync watcher for multi-replica swarm mode.
    let sync_ms: u64 = env_or("RGS_CLUSTER_SYNC_MS", "1000").parse().unwrap_or(1000).max(200);
    let sync_svc = svc.clone();
    let sync_gwc = gwc.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(sync_ms));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        tick.tick().await;
        loop {
            tick.tick().await;
            let cat_changed = match sync_svc.catalog.sync_if_changed() {
                Ok(true) => {
                    sync_svc.stores.clear_cache();
                    sync_svc.style_cache.clear();
                    sync_svc.wms_caps_cache.clear();
                    sync_gwc.clear_hot_cache();
                    info!("Cluster sync: reloaded catalog and cleared caches");
                    true
                }
                Ok(false) => false,
                Err(e) => {
                    warn!("Cluster sync catalog reload error: {e}");
                    false
                }
            };
            let sec_changed = match sync_svc.security.sync_if_changed() {
                Ok(true) => {
                    info!("Cluster sync: reloaded security state");
                    true
                }
                Ok(false) => false,
                Err(e) => {
                    warn!("Cluster sync security reload error: {e}");
                    false
                }
            };
            let gwc_evicted = sync_gwc.sync_cluster_epochs();
            if gwc_evicted > 0 {
                info!("Cluster sync: evicted hot tiles for {gwc_evicted} truncated layer(s)");
            }
            if cat_changed || sec_changed {
                sync_svc.audit.reload_from_disk();
            }
        }
    });

    let app = build_app(svc, gwc, &context_path);

    let addr: SocketAddr = format!("{host}:{port}").parse()?;
    info!("Listening on http://{addr}{context_path}/web/ (instance={}, sync={}ms)", rgs_server::resolve_instance_id(), sync_ms);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    info!("ROWS shut down cleanly.");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
