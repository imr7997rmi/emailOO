//! emailOO: Settings → Activity. Refreshes the per-account download progress
//! every few seconds while that page is open.

use super::*;
use flectar_mail_core::models::{AccountActivity, DownloadScope, Provider};
use slint::Model;

fn day(ms: i64) -> String {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|date| date.format("%d/%m/%Y").to_string())
        .unwrap_or_default()
}

fn thousands(value: i64) -> String {
    let digits = value.abs().to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    if value < 0 { format!("-{out}") } else { out }
}

/// "850 MB", "1,2 GB" (binary units, Spanish decimal comma).
fn size(bytes: i64) -> String {
    let bytes = bytes.max(0) as f64;
    let (value, unit) = if bytes >= 1024.0 * 1024.0 * 1024.0 {
        (bytes / (1024.0 * 1024.0 * 1024.0), "GB")
    } else if bytes >= 1024.0 * 1024.0 {
        (bytes / (1024.0 * 1024.0), "MB")
    } else {
        (bytes / 1024.0, "KB")
    };
    let text = if value >= 100.0 || unit == "KB" {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    };
    format!("{} {unit}", text.replace('.', ","))
}

/// Shown under the account in Settings → Accounts too.
fn storage_label(activity: &AccountActivity) -> String {
    format!(
        "Ocupa {} en este Mac · {} en el servidor (mensajes descargados)",
        size(activity.local_bytes),
        size(activity.server_bytes)
    )
}

fn row(activity: &AccountActivity, now: i64) -> ActivityRow {
    let syncing = activity.sync_state == "syncing";
    let error = activity.sync_error.as_deref().is_some_and(|text| !text.trim().is_empty())
        || activity.sync_state == "error";

    // Progress by date: from today back to the history cutoff.
    let (progress, known) = match (activity.cutoff_ms, activity.oldest_ms) {
        (Some(cutoff), Some(oldest)) if now > cutoff => {
            (((now - oldest) as f32 / (now - cutoff) as f32).clamp(0.0, 1.0), true)
        }
        _ => (0.0, false),
    };
    // Only the sync engine knows the history is complete; dates alone can
    // reach the cutoff while older pages are still on their way.
    let done = activity.backfill_done;
    let progress = if done { 1.0 } else { progress.min(0.99) };

    let status = if error {
        "Error".to_owned()
    } else if done && syncing {
        "Completa · actualizando".to_owned()
    } else if done {
        "Completa".to_owned()
    } else if known {
        format!("Descargando · {} %", (progress * 100.0).round() as i32)
    } else if syncing {
        "Descargando".to_owned()
    } else {
        "En espera".to_owned()
    };

    let mut lines = Vec::new();
    let mut first = format!("{} mensajes", thousands(activity.messages));
    if let Some(oldest) = activity.oldest_ms {
        first.push_str(&format!(" · el más antiguo del {}", day(oldest)));
    }
    match activity.cutoff_ms {
        Some(cutoff) => first.push_str(&format!(" · objetivo: hasta el {}", day(cutoff))),
        None => first.push_str(" · objetivo: todo el historial"),
    }
    lines.push(first);
    let mut second = format!(
        "{} con el contenido descargado (el resto se descarga al abrirlo)",
        thousands(activity.bodies)
    );
    if activity.provider != Provider::Gmail && activity.folders_total > 0 && !done {
        second.push_str(&format!(
            " · carpetas pendientes: {} de {}",
            activity.folders_pending, activity.folders_total
        ));
    }
    lines.push(second);
    lines.push(storage_label(activity));
    if let Some(sync_error) = activity.sync_error.as_deref().filter(|text| !text.trim().is_empty()) {
        lines.push(format!("Error: {}", sync_error.trim()));
    }
    if activity.failures > 0 {
        let reason = activity
            .last_failure
            .as_deref()
            .map(|text| format!(" ({})", text.trim()))
            .unwrap_or_default();
        lines.push(format!(
            "{} mensajes no se pudieron descargar y se reintentarán{reason}",
            thousands(activity.failures)
        ));
    }

    // Second bar: what is kept for offline use, per the account's setting.
    let (has_content, content_label, content_progress) = match activity.download_scope {
        DownloadScope::Headers => (false, String::new(), 0.0),
        DownloadScope::Body => {
            let ratio = if activity.messages > 0 {
                activity.bodies as f32 / activity.messages as f32
            } else {
                0.0
            };
            (
                true,
                format!("Contenido · {} %", (ratio.clamp(0.0, 1.0) * 100.0).round() as i32),
                ratio,
            )
        }
        DownloadScope::Everything => {
            let ratio = if activity.server_bytes > 0 {
                activity.local_bytes as f32 / activity.server_bytes as f32
            } else {
                0.0
            };
            (
                true,
                format!(
                    "Contenido y adjuntos · {} %",
                    (ratio.clamp(0.0, 1.0) * 100.0).round() as i32
                ),
                ratio,
            )
        }
    };

    ActivityRow {
        has_content,
        content_label: content_label.into(),
        content_progress,
        email: activity.email.clone().into(),
        status: status.into(),
        detail: lines.join("\n").into(),
        progress,
        known,
        done,
        error,
    }
}

pub(super) fn register(
    app: &AppWindow,
    state: &Rc<RefCell<InboxState>>,
    runtime: &Rc<tokio::runtime::Runtime>,
) {
    let weak = app.as_weak();
    let state = Rc::clone(state);
    let runtime = Rc::clone(runtime);
    let busy = Rc::new(std::cell::Cell::new(false));
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(2), move || {
        let Some(app) = weak.upgrade() else { return };
        let tab = app.get_settings_tab();
        if busy.get() || !app.get_settings_open() || !matches!(tab.as_str(), "Activity" | "Accounts") {
            return;
        }
        let Some(core) = state
            .borrow()
            .core
            .as_ref()
            .map(|core| core.account_preferences_core())
        else {
            return;
        };
        busy.set(true);
        let task = runtime.spawn(async move { core.account_activity().await });
        let weak = weak.clone();
        let busy = Rc::clone(&busy);
        let _ = slint::spawn_local(async move {
            let result = task.await;
            busy.set(false);
            let Some(app) = weak.upgrade() else { return };
            let ui = app.global::<ActivityUi>();
            match result {
                Ok(Ok(accounts)) => {
                    let now = chrono::Utc::now().timestamp_millis();
                    let rows = accounts.iter().map(|activity| row(activity, now)).collect::<Vec<_>>();
                    // Settings → Accounts shows each account's size as well.
                    let connected = app.get_connected_accounts();
                    for index in 0..connected.row_count() {
                        let Some(mut account) = connected.row_data(index) else { continue };
                        let Some(activity) = accounts
                            .iter()
                            .find(|activity| activity.account_id == i64::from(account.id))
                        else {
                            continue;
                        };
                        let label = slint::SharedString::from(storage_label(activity));
                        if account.storage_label != label {
                            account.storage_label = label;
                            connected.set_row_data(index, account);
                        }
                    }
                    ui.set_rows(ModelRc::new(VecModel::from(rows)));
                    ui.set_updated(
                        format!("Actualizado a las {}", Local::now().format("%H:%M:%S")).into(),
                    );
                }
                Ok(Err(error)) => ui.set_updated(format!("No se pudo leer la actividad: {error}").into()),
                Err(error) => ui.set_updated(format!("No se pudo leer la actividad: {error}").into()),
            }
        });
    });
    // Lives as long as the app.
    std::mem::forget(timer);
}
