//! `--features bench`: a copy of the app for the one-Mac glass-to-glass bench (docs/PERFORMANCE.md), built with its
//! own identifier next to an installed app. It keeps secrets in its data folder, never in the keychain. With
//! `RC_BENCH_CONNECT="<id> <password>"` it connects on start and puts the session window at
//! `RC_BENCH_WINDOW="x,y,w,h"` (points), above other windows, so no mouse or keyboard is needed. It leaves the
//! installed app's login item alone.

use tauri::{AppHandle, LogicalPosition, LogicalSize};

use crate::commands::BackendState;
use crate::windows;

pub fn start(app: &AppHandle, backend: BackendState) {
    let Ok(target) = std::env::var("RC_BENCH_CONNECT") else {
        return;
    };
    let mut parts = target.split_whitespace().map(str::to_string);
    let (Some(id), Some(password)) = (parts.next(), parts.next()) else {
        tracing::warn!("RC_BENCH_CONNECT needs \"<id> <password>\"");
        return;
    };
    let rect: Option<Vec<f64>> = std::env::var("RC_BENCH_WINDOW")
        .ok()
        .map(|v| v.split(',').filter_map(|n| n.trim().parse().ok()).collect());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let session_id = match backend.connect(id.clone(), Some(password), false).await {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("bench connect failed: {e:?}");
                return;
            }
        };
        let device_id = rc_proto::id::normalize_id(&id).unwrap_or(id);
        match windows::open_session(&app, &session_id, &device_id) {
            Ok(w) => {
                let _ = w.set_always_on_top(true);
                if let Some([x, y, width, height]) = rect.as_deref() {
                    let _ = w.set_size(LogicalSize::new(*width, *height));
                    let _ = w.set_position(LogicalPosition::new(*x, *y));
                }
            }
            Err(e) => tracing::warn!("bench session window: {e}"),
        }
    });
}
