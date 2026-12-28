use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorSeverity {
    Info,
    Warning,
    Error,
    Critical,
}

impl ErrorSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorRecoveryAction {
    Retry,
    Reconnect,
    OpenSettings,
    DownloadUpdate,
    Dismiss,
}

#[derive(Debug, Clone)]
pub struct AppError {
    pub code: &'static str,
    pub severity: ErrorSeverity,
    pub title: String,
    pub message: String,
    pub steps: Vec<String>,
    pub action: ErrorRecoveryAction,
    pub technical_details: Option<String>,
    pub timestamp: String,
}

impl AppError {
    pub fn by_code(code: &'static str) -> Self {
        match code {
            "DB-1001" => Self::new(
                "DB-1001",
                ErrorSeverity::Warning,
                "Invalid Support Code",
                "A DeskBridge support code must be 6 digits (for example, 842-915).",
                vec![
                    "Check the 6-digit support code provided by your technician.".into(),
                    "Or click Paste if you copied a full invite link.".into(),
                ],
                ErrorRecoveryAction::Dismiss,
            ),
            "DB-1002" => Self::new(
                "DB-1002",
                ErrorSeverity::Warning,
                "Incomplete Security Invite Link",
                "The security key (#k=...) at the end of your invite link appears cut off or invalid.",
                vec![
                    "Ask your technician to resend the full invite link or 6-digit code.".into(),
                    "Paste the complete link without dropping any characters at the end.".into(),
                ],
                ErrorRecoveryAction::Dismiss,
            ),
            "DB-1003" => Self::new(
                "DB-1003",
                ErrorSeverity::Error,
                "Support Code Not Found or Expired",
                "This support session does not exist or has already expired on the server.",
                vec![
                    "Double-check the 6-digit code with your technician.".into(),
                    "Ask your technician to start a fresh support session.".into(),
                ],
                ErrorRecoveryAction::Retry,
            ),
            "DB-1004" => Self::new(
                "DB-1004",
                ErrorSeverity::Info,
                "Support Session Ended",
                "This support session has ended cleanly.",
                vec!["Enter a new 6-digit code if you need more help.".into()],
                ErrorRecoveryAction::Dismiss,
            ),
            "DB-1005" => Self::new(
                "DB-1005",
                ErrorSeverity::Warning,
                "Session Connected Elsewhere",
                "Another DeskBridge window took over this support session.",
                vec!["Close any duplicate DeskBridge windows and try again if needed.".into()],
                ErrorRecoveryAction::Reconnect,
            ),
            "DB-1006" => Self::new(
                "DB-1006",
                ErrorSeverity::Warning,
                "Support Request Declined",
                "Screen sharing and remote control were declined.",
                vec!["Start a new connection whenever you are ready.".into()],
                ErrorRecoveryAction::Dismiss,
            ),
            "DB-2001" => Self::new(
                "DB-2001",
                ErrorSeverity::Error,
                "Cannot Reach DeskBridge Server",
                "Unable to contact the DeskBridge relay server over the internet.",
                vec![
                    "Verify your internet connection is online.".into(),
                    "If on a company network or VPN, ensure outbound HTTPS/WebSockets are allowed.".into(),
                    "Share error code DB-2001 with your technician if this continues.".into(),
                ],
                ErrorRecoveryAction::Retry,
            ),
            "DB-2002" => Self::new(
                "DB-2002",
                ErrorSeverity::Error,
                "Secure Connection Blocked (TLS / Certificate)",
                "Windows or your network security proxy rejected the server TLS certificate.",
                vec![
                    "Confirm your Windows system clock and date are accurate.".into(),
                    "Check if an antivirus HTTPS scanner or corporate proxy is blocking the connection.".into(),
                ],
                ErrorRecoveryAction::OpenSettings,
            ),
            "DB-2003" => Self::new(
                "DB-2003",
                ErrorSeverity::Error,
                "Connection Timed Out",
                "The DeskBridge server took too long to respond.",
                vec![
                    "Check your internet connection stability.".into(),
                    "Click Try Again to reconnect.".into(),
                ],
                ErrorRecoveryAction::Retry,
            ),
            "DB-2004" => Self::new(
                "DB-2004",
                ErrorSeverity::Error,
                "Connection Lost",
                "The connection was interrupted and could not automatically recover.",
                vec![
                    "Check that your internet or Wi-Fi is still connected.".into(),
                    "Re-enter the 6-digit code or ask your technician for a fresh session.".into(),
                ],
                ErrorRecoveryAction::Reconnect,
            ),
            "DB-2005" => Self::new(
                "DB-2005",
                ErrorSeverity::Warning,
                "Too Many Connection Attempts",
                "Too many failed connection attempts occurred in a short window.",
                vec!["Wait a few minutes before retrying.".into()],
                ErrorRecoveryAction::Dismiss,
            ),
            "DB-3001" => Self::new(
                "DB-3001",
                ErrorSeverity::Warning,
                "Connection Settings Out of Sync",
                "Your invite security key differs from the technician console.",
                vec![
                    "Click Reconnect to sync a fresh verified encryption key automatically.".into(),
                    "Verify the 6-character security code matches on both screens.".into(),
                ],
                ErrorRecoveryAction::Reconnect,
            ),
            "DB-3002" => Self::new(
                "DB-3002",
                ErrorSeverity::Error,
                "Encryption Handshake Failed",
                "DeskBridge could not complete the end-to-end encryption handshake.",
                vec![
                    "Disconnect and reconnect to the support session.".into(),
                    "Ensure both sides are running the latest version of DeskBridge.".into(),
                ],
                ErrorRecoveryAction::Reconnect,
            ),
            "DB-3003" => Self::new(
                "DB-3003",
                ErrorSeverity::Error,
                "Unverified Frame Blocked",
                "An incoming message failed end-to-end encryption verification and was rejected.",
                vec!["Click Reconnect to refresh session keys safely.".into()],
                ErrorRecoveryAction::Reconnect,
            ),
            "DB-5001" => Self::new(
                "DB-5001",
                ErrorSeverity::Warning,
                "Required Update Needed",
                "This DeskBridge version is older than the minimum required security release.",
                vec!["Download the latest update to continue safely.".into()],
                ErrorRecoveryAction::DownloadUpdate,
            ),
            "DB-5002" => Self::new(
                "DB-5002",
                ErrorSeverity::Warning,
                "Saved Passcode Reset",
                "Saved unattended credentials could not be unlocked under this Windows account.",
                vec!["A new unattended passcode was created automatically for security.".into()],
                ErrorRecoveryAction::OpenSettings,
            ),
            "DB-5003" => Self::new(
                "DB-5003",
                ErrorSeverity::Warning,
                "Invalid Custom Server Address",
                "Custom server URLs must start with https:// (or http://localhost for local testing).",
                vec!["Update the server URL in Technician -> Advanced Server Settings.".into()],
                ErrorRecoveryAction::OpenSettings,
            ),
            "DB-5004" => Self::new(
                "DB-5004",
                ErrorSeverity::Warning,
                "Administrator Approval Canceled",
                "Windows User Account Control (UAC) approval was canceled, so the DeskBridge Windows System Service was not changed.",
                vec![
                    "Check 'Enable Unattended Access (Windows System Service)' again and click Yes on the UAC prompt.".into(),
                    "Or open Settings -> Privacy & Unattended to enable user sign-in standby without Administrator rights.".into(),
                ],
                ErrorRecoveryAction::Dismiss,
            ),
            "DB-5005" => Self::new(
                "DB-5005",
                ErrorSeverity::Error,
                "Windows Service Setup Failed",
                "DeskBridge could not install, update, or remove its Windows System Service.",
                vec![
                    "Ensure you have Administrator credentials available when prompted by Windows UAC.".into(),
                    "Ensure you are using the standard DeskBridge Windows Installer or Portable EXE (not the Microsoft Store MSIX edition).".into(),
                    "Share error code DB-5005 and C:\\ProgramData\\DeskBridge\\service-setup.log with support if needed.".into(),
                ],
                ErrorRecoveryAction::Dismiss,
            ),
            "DB-9001" => Self::new(
                "DB-9001",
                ErrorSeverity::Critical,
                "Desktop Window Could Not Open",
                "DeskBridge could not initialize its desktop window.",
                vec![
                    "Make sure you launched DeskBridge inside an interactive Windows desktop session.".into(),
                    "Share error code DB-9001 and the saved log file with support.".into(),
                ],
                ErrorRecoveryAction::Dismiss,
            ),
            "DB-9002" => Self::new(
                "DB-9002",
                ErrorSeverity::Critical,
                "Graphics Surface Unavailable",
                "DeskBridge could not create a drawing surface for the window.",
                vec![
                    "Check Windows display settings or graphics drivers and relaunch DeskBridge.".into(),
                ],
                ErrorRecoveryAction::Dismiss,
            ),
            "DB-9003" => Self::new(
                "DB-9003",
                ErrorSeverity::Critical,
                "Background Network Service Failed",
                "DeskBridge could not start its background networking engine.",
                vec!["Close other heavy apps or restart Windows, then relaunch DeskBridge.".into()],
                ErrorRecoveryAction::Dismiss,
            ),
            _ => Self::new(
                "DB-9004",
                ErrorSeverity::Critical,
                "Unexpected Application Error",
                "DeskBridge encountered an unexpected error and needed to close safely.",
                vec![
                    "Relaunch DeskBridge and try your action again.".into(),
                    "Share error code DB-9004 and the saved log file with your technician.".into(),
                ],
                ErrorRecoveryAction::Dismiss,
            ),
        }
    }

    pub fn uac_canceled(can_elevate: bool) -> Self {
        if can_elevate {
            Self::by_code("DB-5004")
        } else {
            Self::new(
                "DB-5004",
                ErrorSeverity::Warning,
                "Administrator Credentials Required",
                "This Windows account is a Standard User (non-admin), so installing DeskBridgeService requires an Administrator username and password.",
                vec![
                    "DeskBridge works normally in Standard User mode — enable User Sign-In Unattended Standby without Administrator rights.".into(),
                    "During a support session, respond to any Windows UAC prompts directly on your screen.".into(),
                    "If an IT Administrator is available, click 'Install System Service (Admin Login)' to enter their credentials.".into(),
                ],
                ErrorRecoveryAction::Dismiss,
            )
        }
    }

    pub fn new(
        code: &'static str,
        severity: ErrorSeverity,
        title: impl Into<String>,
        message: impl Into<String>,
        steps: Vec<String>,
        action: ErrorRecoveryAction,
    ) -> Self {
        Self {
            code,
            severity,
            title: title.into(),
            message: message.into(),
            steps,
            action,
            technical_details: None,
            timestamp: now_utc_iso(),
        }
    }

    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        let msg = message.into();
        if !msg.trim().is_empty() {
            self.message = msg;
        }
        self
    }

    pub fn with_technical(mut self, raw: impl Into<String>) -> Self {
        let cleaned = sanitize_technical_details(&raw.into());
        if !cleaned.is_empty() {
            self.technical_details = Some(cleaned);
        }
        self
    }
}

pub fn sanitize_technical_details(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(600));
    let mut rest = raw.trim();
    while !rest.is_empty() {
        if let Some(pos) = rest.find("#k=") {
            out.push_str(&rest[..pos]);
            out.push_str("#k=[REDACTED]");
            let after = &rest[pos + 3..];
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(after.len());
            rest = &after[end..];
            continue;
        }
        if let Some(pos) = rest.find("Bearer ") {
            out.push_str(&rest[..pos]);
            out.push_str("Bearer [REDACTED]");
            let after = &rest[pos + 7..];
            let end = after
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '}'))
                .unwrap_or(after.len());
            rest = &after[end..];
            continue;
        }
        if let Some(pos) = rest.find("db_pat_") {
            out.push_str(&rest[..pos]);
            out.push_str("db_pat_[REDACTED]");
            let after = &rest[pos + 7..];
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
                .unwrap_or(after.len());
            rest = &after[end..];
            continue;
        }
        out.push_str(rest);
        break;
    }
    if out.len() > 600 {
        let mut idx = 600;
        while idx > 0 && !out.is_char_boundary(idx) {
            idx -= 1;
        }
        out.truncate(idx);
        out.push_str("...");
    }
    out
}

pub fn classify_ws_connect_error(err: &str, was_connected: bool) -> AppError {
    let lower = err.to_ascii_lowercase();
    if lower.contains("404") || lower.contains("not found") {
        return AppError::by_code("DB-1003").with_technical(err);
    }
    if lower.contains("429") || lower.contains("rate limit") || lower.contains("too many") {
        return AppError::by_code("DB-2005").with_technical(err);
    }
    if lower.contains("certificate")
        || lower.contains("tls")
        || lower.contains("ssl")
        || lower.contains("unknownissuer")
        || lower.contains("invalidpeer")
    {
        return AppError::by_code("DB-2002").with_technical(err);
    }
    if lower.contains("timed out") || lower.contains("timeout") || lower.contains("10060") {
        return AppError::by_code("DB-2003").with_technical(err);
    }
    if was_connected {
        return AppError::by_code("DB-2004").with_technical(err);
    }
    if lower.contains("dns")
        || lower.contains("lookup")
        || lower.contains("no such host")
        || lower.contains("11001")
        || lower.contains("refused")
        || lower.contains("unreachable")
        || lower.contains("failed to connect")
        || lower.contains("connection reset")
    {
        return AppError::by_code("DB-2001").with_technical(err);
    }
    AppError::by_code("DB-2001").with_technical(err)
}

pub fn classify_server_message(message: &str) -> AppError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("not found") || lower.contains("expired") {
        return AppError::by_code("DB-1003").with_message(message).with_technical(message);
    }
    if lower.contains("declined") {
        return AppError::by_code("DB-1006").with_message(message);
    }
    if lower.contains("another window") {
        return AppError::by_code("DB-1005").with_message(message);
    }
    if lower.contains("rate") || lower.contains("429") || lower.contains("too many") {
        return AppError::by_code("DB-2005").with_message(message);
    }
    AppError::by_code("DB-1004")
        .with_message(message)
        .with_technical(message)
}

pub fn format_diagnostic_report(
    err: &AppError,
    server_url: Option<&str>,
    session_code: Option<&str>,
) -> String {
    let mut lines = vec![
        format!("DeskBridge Diagnostic Report [{}]", err.code),
        format!("Title: {}", err.title),
        format!("Severity: {}", err.severity.as_str()),
        format!("Message: {}", err.message),
        format!("Timestamp: {}", err.timestamp),
        format!("App Version: v{}", env!("CARGO_PKG_VERSION")),
        format!("Platform: {}/{}", std::env::consts::OS, std::env::consts::ARCH),
    ];
    if let Some(code) = session_code.filter(|s| !s.is_empty()) {
        lines.push(format!("Session Code: {code}"));
    }
    if let Some(url) = server_url.filter(|s| !s.is_empty()) {
        lines.push(format!("Server: {}", sanitize_technical_details(url)));
    }
    if let Some(tech) = &err.technical_details {
        lines.push(format!("Technical Details: {tech}"));
    }
    lines.join("\n")
}

pub fn write_crash_log(err: &AppError) -> Option<PathBuf> {
    let dir = crate::config::app_data_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("last-error.log");
    let report = format_diagnostic_report(err, None, None);
    fs::write(&path, report).ok()?;
    Some(path)
}

pub fn show_fatal_error_dialog(err: &AppError) {
    let log_path = write_crash_log(err);
    let mut body = format!(
        "Error Code: {}\n\n{}\n",
        err.code, err.message
    );
    if !err.steps.is_empty() {
        body.push_str("\nWhat to try next:\n");
        for (i, s) in err.steps.iter().enumerate() {
            body.push_str(&format!("{}. {s}\n", i + 1));
        }
    }
    if let Some(p) = &log_path {
        body.push_str(&format!("\nDiagnostic log saved to:\n{}\n", p.display()));
    }
    if let Some(tech) = &err.technical_details {
        body.push_str(&format!("\nTechnical details: {tech}\n"));
    }

    let title = format!("DeskBridge — Error {}", err.code);
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
        };
        let title_w: Vec<u16> = OsStr::new(&title).encode_wide().chain(Some(0)).collect();
        let body_w: Vec<u16> = OsStr::new(&body).encode_wide().chain(Some(0)).collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                body_w.as_ptr(),
                title_w.as_ptr(),
                MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TOPMOST,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        eprintln!("[{title}]\n{body}");
        #[cfg(target_os = "macos")]
        {
            if !crate::autostart::is_mas_sandboxed() {
                let _ = std::process::Command::new("osascript")
                    .args([
                        "-e",
                        &format!(
                            "display alert \"{}\" message \"{}\" as critical",
                            title.replace('"', "'"),
                            body.replace('"', "'").replace('\n', "\\n")
                        ),
                    ])
                    .output();
            }
        }
    }
}

fn now_utc_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let sod = secs % 86_400;
    let hour = sod / 3_600;
    let min = (sod % 3_600) / 60;
    let sec = sod % 60;

    // Howard Hinnant's civil-from-days algorithm
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_ws_and_network_errors_accurately() {
        assert_eq!(classify_ws_connect_error("HTTP error: 404 Not Found", false).code, "DB-1003");
        assert_eq!(classify_ws_connect_error("HTTP error: 429 Too Many Requests", false).code, "DB-2005");
        assert_eq!(classify_ws_connect_error("TLS handshake failed: UnknownIssuer", false).code, "DB-2002");
        assert_eq!(classify_ws_connect_error("failed to lookup address (os error 11001)", false).code, "DB-2001");
        assert_eq!(classify_ws_connect_error("operation timed out", false).code, "DB-2003");
        assert_eq!(classify_ws_connect_error("connection reset by peer", true).code, "DB-2004");
    }

    #[test]
    fn redacts_secrets_and_formats_diagnostic_report() {
        let raw = "connect https://support.kabronkline.com/join/842-915#k=SECRET_PSK_999 Bearer tok_secret_123 db_pat_abc987";
        let sanitized = sanitize_technical_details(raw);
        assert!(!sanitized.contains("SECRET_PSK_999"));
        assert!(!sanitized.contains("tok_secret_123"));
        assert!(!sanitized.contains("db_pat_abc987"));
        assert!(sanitized.contains("#k=[REDACTED]"));

        let err = AppError::by_code("DB-2001").with_technical(raw);
        let report = format_diagnostic_report(&err, Some("https://support.kabronkline.com"), Some("842-915"));
        assert!(report.contains("[DB-2001]"));
        assert!(report.contains("Session Code: 842-915"));
        assert!(!report.contains("SECRET_PSK_999"));
    }

    #[test]
    fn uac_canceled_tailors_copy_for_standard_user() {
        let admin_err = AppError::uac_canceled(true);
        assert_eq!(admin_err.code, "DB-5004");
        assert_eq!(admin_err.title, "Administrator Approval Canceled");

        let std_err = AppError::uac_canceled(false);
        assert_eq!(std_err.code, "DB-5004");
        assert_eq!(std_err.title, "Administrator Credentials Required");
        assert!(std_err.message.contains("Standard User"));
        assert!(std_err
            .steps
            .iter()
            .any(|s| s.contains("User Sign-In Unattended Standby")));
    }
}
