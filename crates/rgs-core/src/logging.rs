use chrono::Utc;
use dashmap::DashMap;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangeEvent {
    pub timestamp: String,
    pub actor: String,
    pub category: String, // "Layer", "Store", "Workspace", "Style", "Security", "Service", "TileCache", "System"
    pub action: String,   // "Created", "Updated", "Deleted", "Uploaded", "Seeded", "Reloaded", "Started"
    pub target: String,
    pub detail: String,
}

pub struct ChangeLog {
    max_entries: usize,
    persist_path: Option<PathBuf>,
    entries: Mutex<VecDeque<ChangeEvent>>,
}

impl ChangeLog {
    pub fn new(max_entries: usize, persist_path: Option<PathBuf>) -> Self {
        let mut entries = VecDeque::with_capacity(max_entries.min(256));
        if let Some(ref p) = persist_path {
            if let Ok(raw) = fs::read_to_string(p) {
                if let Ok(list) = serde_json::from_str::<Vec<ChangeEvent>>(&raw) {
                    for e in list.into_iter().take(max_entries) {
                        entries.push_back(e);
                    }
                }
            }
        }
        Self {
            max_entries,
            persist_path,
            entries: Mutex::new(entries),
        }
    }

    pub fn record(
        &self,
        actor: impl Into<String>,
        category: impl Into<String>,
        action: impl Into<String>,
        target: impl Into<String>,
        detail: impl Into<String>,
    ) {
        let ev = ChangeEvent {
            timestamp: Utc::now().format("%Y-%m-%d %H:%M:%S UTC").to_string(),
            actor: actor.into(),
            category: category.into(),
            action: action.into(),
            target: target.into(),
            detail: detail.into(),
        };
        let snapshot: Option<Vec<ChangeEvent>> = {
            let mut g = self.entries.lock();
            if g.len() >= self.max_entries {
                g.pop_front();
            }
            g.push_back(ev);
            if self.persist_path.is_some() {
                Some(g.iter().cloned().collect())
            } else {
                None
            }
        };
        if let (Some(ref p), Some(list)) = (&self.persist_path, snapshot) {
            if let Ok(json) = serde_json::to_vec_pretty(&list) {
                let _ = crate::catalog::atomic_write(p, &json);
            }
        }
    }

    pub fn reload_from_disk(&self) {
        if let Some(ref p) = self.persist_path {
            if let Ok(raw) = fs::read_to_string(p) {
                if let Ok(list) = serde_json::from_str::<Vec<ChangeEvent>>(&raw) {
                    let mut g = self.entries.lock();
                    g.clear();
                    for e in list.into_iter().take(self.max_entries) {
                        g.push_back(e);
                    }
                }
            }
        }
    }

    pub fn recent(&self, limit: usize) -> Vec<ChangeEvent> {
        self.entries.lock().iter().rev().take(limit).cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.entries.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.lock().is_empty()
    }

    #[allow(dead_code)]
    fn _keep_path(_: &Path) {}
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: String,
    pub target: String,
    pub message: String,
}

pub struct LogBuffer {
    max_entries: usize,
    entries: Mutex<VecDeque<LogEntry>>,
}

impl LogBuffer {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries,
            entries: Mutex::new(VecDeque::with_capacity(max_entries.min(512))),
        }
    }

    pub fn push(&self, level: &str, target: &str, message: impl Into<String>) {
        let mut g = self.entries.lock();
        if g.len() >= self.max_entries {
            g.pop_front();
        }
        g.push_back(LogEntry {
            timestamp: Utc::now().format("%Y-%m-%d %H:%M:%S%.3f").to_string(),
            level: level.to_string(),
            target: target.to_string(),
            message: message.into(),
        });
    }

    pub fn recent(&self, limit: usize) -> Vec<LogEntry> {
        let g = self.entries.lock();
        g.iter().rev().take(limit).cloned().collect()
    }

    pub fn clear(&self) {
        self.entries.lock().clear();
    }
}

pub struct RequestStats {
    pub total_requests: AtomicU64,
    pub total_errors: AtomicU64,
    pub by_service: DashMap<String, u64>,
    pub by_status: DashMap<u16, u64>,
    pub total_latency_ms: AtomicU64,
    pub started_at: chrono::DateTime<Utc>,
}

impl Default for RequestStats {
    fn default() -> Self {
        Self::new()
    }
}

impl RequestStats {
    pub fn new() -> Self {
        Self {
            total_requests: AtomicU64::new(0),
            total_errors: AtomicU64::new(0),
            by_service: DashMap::new(),
            by_status: DashMap::new(),
            total_latency_ms: AtomicU64::new(0),
            started_at: Utc::now(),
        }
    }

    pub fn record(&self, service: &str, status: u16, latency_ms: u64) {
        self.total_requests.fetch_add(1, Ordering::Relaxed);
        if status >= 400 {
            self.total_errors.fetch_add(1, Ordering::Relaxed);
        }
        self.total_latency_ms.fetch_add(latency_ms, Ordering::Relaxed);
        *self.by_service.entry(service.to_string()).or_insert(0) += 1;
        *self.by_status.entry(status).or_insert(0) += 1;
    }

    pub fn uptime_seconds(&self) -> i64 {
        (Utc::now() - self.started_at).num_seconds().max(0)
    }

    pub fn snapshot(&self) -> serde_json::Value {
        let total = self.total_requests.load(Ordering::Relaxed);
        let errors = self.total_errors.load(Ordering::Relaxed);
        let latency = self.total_latency_ms.load(Ordering::Relaxed);
        let avg_ms = if total > 0 { latency as f64 / total as f64 } else { 0.0 };
        let services: serde_json::Map<String, serde_json::Value> = self
            .by_service
            .iter()
            .map(|e| (e.key().clone(), serde_json::json!(*e.value())))
            .collect();
        let statuses: serde_json::Map<String, serde_json::Value> = self
            .by_status
            .iter()
            .map(|e| (e.key().to_string(), serde_json::json!(*e.value())))
            .collect();
        serde_json::json!({
            "started_at": self.started_at.to_rfc3339(),
            "uptime_seconds": self.uptime_seconds(),
            "total_requests": total,
            "total_errors": errors,
            "avg_latency_ms": (avg_ms * 100.0).round() / 100.0,
            "by_service": services,
            "by_status": statuses,
        })
    }
}
