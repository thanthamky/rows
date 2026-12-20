use crate::{StoreError, StoreResult};
use rgs_core::BoundingBox;
use std::time::Duration;

/// Lightweight Cascaded WMS client for proxying remote WMS layers.
pub struct WmsCascadeClient {
    client: reqwest::Client,
    pub base_url: String,
    pub username: Option<String>,
    pub password: Option<String>,
}

impl WmsCascadeClient {
    pub fn new(base_url: String, username: Option<String>, password: Option<String>, timeout_sec: u64) -> Self {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(timeout_sec.max(5)))
            .build()
            .unwrap_or_default();
        Self {
            client,
            base_url,
            username,
            password,
        }
    }

    pub async fn get_map(
        &self,
        layer: &str,
        srs: &str,
        bbox: &BoundingBox,
        width: u32,
        height: u32,
        format: &str,
        transparent: bool,
    ) -> StoreResult<(Vec<u8>, String)> {
        let sep = if self.base_url.contains('?') { '&' } else { '?' };
        let url = format!(
            "{}{sep}SERVICE=WMS&VERSION=1.1.1&REQUEST=GetMap&LAYERS={layer}&STYLES=&SRS={srs}&BBOX={},{},{},{}&WIDTH={width}&HEIGHT={height}&FORMAT={format}&TRANSPARENT={transparent}",
            self.base_url, bbox.minx, bbox.miny, bbox.maxx, bbox.maxy
        );
        let mut req = self.client.get(&url);
        if let (Some(u), Some(p)) = (&self.username, &self.password) {
            req = req.basic_auth(u, Some(p));
        }
        let resp = req
            .send()
            .await
            .map_err(|e| StoreError::Connection(format!("Cascaded WMS request failed: {e}")))?;
        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/png")
            .to_string();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| StoreError::Connection(format!("Cascaded WMS body failed: {e}")))?;
        Ok((bytes.to_vec(), ct))
    }
}
