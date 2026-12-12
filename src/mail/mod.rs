//! Email transaksional lewat SMTP (reset kata sandi, undangan, notifikasi) — fitur `mail`.
//!
//! - Konfigurasi dari env (`SMTP_HOST`, `SMTP_PORT`, `SMTP_SECURITY`, `SMTP_USERNAME`,
//!   `SMTP_PASSWORD`, `SMTP_FROM`, `SMTP_TIMEOUT_SECS`); tanpa `SMTP_HOST` pengiriman dianggap
//!   tidak dikonfigurasi (`MailConfig::from_env` mengembalikan `None`).
//! - `SMTP_SECURITY`: `starttls` (default, port 587), `tls` (TLS langsung, port 465), atau `none`
//!   (hanya untuk penangkap lokal seperti Mailpit; jangan dipakai ke server di internet).
//! - Pesan selalu berisi versi teks; versi HTML opsional (`multipart/alternative`).
//! - Alamat & header divalidasi `lettre`, sehingga input pengguna tidak bisa menyisipkan header.

use std::{env, fmt, time::Duration};

use lettre::{
    message::{header::ContentType, Mailbox, MultiPart, SinglePart},
    transport::smtp::{authentication::Credentials, client::Tls, client::TlsParameters},
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};

use crate::error::AppError;

/// Batas waktu koneksi + perintah SMTP bawaan.
pub const DEFAULT_SMTP_TIMEOUT_SECS: u64 = 10;

/// Mode keamanan koneksi SMTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmtpSecurity {
    /// Tanpa TLS (penangkap email lokal, misal Mailpit).
    None,
    /// Mulai polos lalu `STARTTLS` (wajib berhasil).
    StartTls,
    /// TLS sejak awal koneksi (SMTPS).
    Tls,
}

impl SmtpSecurity {
    pub fn parse(raw: &str) -> Result<Self, AppError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "plain" => Ok(Self::None),
            "" | "starttls" => Ok(Self::StartTls),
            "tls" | "ssl" | "smtps" => Ok(Self::Tls),
            other => Err(AppError::Internal(format!(
                "SMTP_SECURITY tidak dikenal: '{other}' (none, starttls, tls)"
            ))),
        }
    }

    pub const fn default_port(self) -> u16 {
        match self {
            Self::None => 25,
            Self::StartTls => 587,
            Self::Tls => 465,
        }
    }
}

/// Konfigurasi SMTP. `Debug` tidak pernah menampilkan password.
#[derive(Clone)]
pub struct MailConfig {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub username: Option<String>,
    pub password: Option<String>,
    /// Pengirim, misal `MejaQ <no-reply@mejaq.id>`.
    pub from: String,
    pub timeout: Duration,
}

impl fmt::Debug for MailConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MailConfig")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("security", &self.security)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("from", &self.from)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl MailConfig {
    /// Membaca env proses. `Ok(None)` bila `SMTP_HOST` kosong (email tidak dikonfigurasi).
    pub fn from_env() -> Result<Option<Self>, AppError> {
        Self::from_lookup(|key| env::var(key).ok())
    }

    /// Seperti [`from_env`](Self::from_env) dengan sumber nilai sendiri (untuk test).
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Option<Self>, AppError> {
        let get = |key: &str| lookup(key).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let Some(host) = get("SMTP_HOST") else {
            return Ok(None);
        };
        let security = SmtpSecurity::parse(&get("SMTP_SECURITY").unwrap_or_default())?;
        let port = match get("SMTP_PORT") {
            Some(raw) => raw
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or_else(|| AppError::Internal(format!("SMTP_PORT tidak valid: '{raw}'")))?,
            None => security.default_port(),
        };
        let from = get("SMTP_FROM")
            .ok_or_else(|| AppError::Internal("SMTP_FROM wajib diisi bila SMTP_HOST diisi".into()))?;
        parse_mailbox(&from).map_err(|_| AppError::Internal(format!("SMTP_FROM tidak valid: '{from}'")))?;
        let username = get("SMTP_USERNAME");
        let password = lookup("SMTP_PASSWORD").filter(|v| !v.is_empty());
        if username.is_some() != password.is_some() {
            return Err(AppError::Internal(
                "SMTP_USERNAME dan SMTP_PASSWORD wajib diisi berpasangan".into(),
            ));
        }
        let timeout_secs = match get("SMTP_TIMEOUT_SECS") {
            Some(raw) => raw
                .parse::<u64>()
                .ok()
                .filter(|s| (1..=120).contains(s))
                .ok_or_else(|| AppError::Internal(format!("SMTP_TIMEOUT_SECS harus 1-120: '{raw}'")))?,
            None => DEFAULT_SMTP_TIMEOUT_SECS,
        };
        Ok(Some(Self {
            host,
            port,
            security,
            username,
            password,
            from,
            timeout: Duration::from_secs(timeout_secs),
        }))
    }
}

/// Satu email keluar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailMessage {
    pub to: String,
    pub subject: String,
    /// Isi teks polos (wajib; dibaca klien email tanpa HTML dan filter spam).
    pub text: String,
    /// Isi HTML opsional.
    pub html: Option<String>,
}

fn parse_mailbox(raw: &str) -> Result<Mailbox, AppError> {
    raw.trim()
        .parse::<Mailbox>()
        .map_err(|e| AppError::BadRequest(format!("Alamat email tidak valid '{raw}': {e}")))
}

/// Menyusun pesan MIME (murni, tanpa jaringan). Subjek dengan baris baru ditolak.
pub fn build_message(from: &Mailbox, email: &EmailMessage) -> Result<Message, AppError> {
    if email.subject.contains(['\r', '\n']) {
        return Err(AppError::BadRequest("Subjek email tidak boleh berisi baris baru".into()));
    }
    let builder = Message::builder()
        .from(from.clone())
        .to(parse_mailbox(&email.to)?)
        .subject(email.subject.clone());
    let text = SinglePart::builder()
        .header(ContentType::TEXT_PLAIN)
        .body(email.text.clone());
    let message = match &email.html {
        Some(html) => builder.multipart(
            MultiPart::alternative().singlepart(text).singlepart(
                SinglePart::builder()
                    .header(ContentType::TEXT_HTML)
                    .body(html.clone()),
            ),
        ),
        None => builder.singlepart(text),
    };
    message.map_err(|e| AppError::Internal(format!("Gagal menyusun email: {e}")))
}

/// Pengirim email SMTP asinkron (koneksi di-*pool*, aman di-*clone* ke banyak handler).
#[derive(Clone)]
pub struct Mailer {
    transport: AsyncSmtpTransport<Tokio1Executor>,
    from: Mailbox,
}

impl fmt::Debug for Mailer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mailer").field("from", &self.from.to_string()).finish_non_exhaustive()
    }
}

impl Mailer {
    pub fn new(config: &MailConfig) -> Result<Self, AppError> {
        let from = parse_mailbox(&config.from)?;
        let tls = || {
            TlsParameters::new(config.host.clone())
                .map_err(|e| AppError::Internal(format!("Konfigurasi TLS SMTP gagal: {e}")))
        };
        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(config.host.clone())
            .port(config.port)
            .timeout(Some(config.timeout));
        builder = match config.security {
            SmtpSecurity::None => builder.tls(Tls::None),
            SmtpSecurity::StartTls => builder.tls(Tls::Required(tls()?)),
            SmtpSecurity::Tls => builder.tls(Tls::Wrapper(tls()?)),
        };
        if let (Some(user), Some(pass)) = (&config.username, &config.password) {
            builder = builder.credentials(Credentials::new(user.clone(), pass.clone()));
        }
        Ok(Self {
            transport: builder.build(),
            from,
        })
    }

    pub fn from_mailbox(&self) -> &Mailbox {
        &self.from
    }

    /// Mengirim satu email; gagal kirim menjadi `AppError::ServiceUnavailable`.
    pub async fn send(&self, email: &EmailMessage) -> Result<(), AppError> {
        let message = build_message(&self.from, email)?;
        self.transport
            .send(message)
            .await
            .map(|_| ())
            .map_err(|e| AppError::ServiceUnavailable(format!("Email gagal dikirim: {e}")))
    }

    /// Cek koneksi + sapaan SMTP (untuk `/ready`).
    pub async fn ping(&self) -> Result<(), AppError> {
        match self.transport.test_connection().await {
            Ok(true) => Ok(()),
            Ok(false) => Err(AppError::ServiceUnavailable("Server SMTP menolak koneksi".into())),
            Err(e) => Err(AppError::ServiceUnavailable(format!("Server SMTP tidak terjangkau: {e}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn lookup(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |key| map.get(key).cloned()
    }

    #[test]
    fn config_is_optional_and_defaults_by_security() {
        assert!(MailConfig::from_lookup(lookup(&[])).unwrap().is_none());
        let c = MailConfig::from_lookup(lookup(&[("SMTP_HOST", "smtp.example.com"), ("SMTP_FROM", "MejaQ <no-reply@example.com>")]))
            .unwrap()
            .unwrap();
        assert_eq!((c.port, c.security, c.timeout), (587, SmtpSecurity::StartTls, Duration::from_secs(10)));
        let c = MailConfig::from_lookup(lookup(&[
            ("SMTP_HOST", "mailpit"),
            ("SMTP_SECURITY", "none"),
            ("SMTP_PORT", "1025"),
            ("SMTP_FROM", "no-reply@mejaq.local"),
        ]))
        .unwrap()
        .unwrap();
        assert_eq!((c.port, c.security), (1025, SmtpSecurity::None));
        assert_eq!(SmtpSecurity::parse("TLS").unwrap().default_port(), 465);
    }

    #[test]
    fn config_rejects_incomplete_or_invalid_values() {
        let base = [("SMTP_HOST", "smtp.example.com"), ("SMTP_FROM", "no-reply@example.com")];
        assert!(MailConfig::from_lookup(lookup(&[("SMTP_HOST", "smtp.example.com")])).is_err(), "tanpa FROM");
        assert!(MailConfig::from_lookup(lookup(&[base[0], ("SMTP_FROM", "bukan alamat")])).is_err());
        assert!(MailConfig::from_lookup(lookup(&[base[0], base[1], ("SMTP_USERNAME", "u")])).is_err(), "username tanpa password");
        assert!(MailConfig::from_lookup(lookup(&[base[0], base[1], ("SMTP_PORT", "0")])).is_err());
        assert!(MailConfig::from_lookup(lookup(&[base[0], base[1], ("SMTP_SECURITY", "maybe")])).is_err());
        assert!(MailConfig::from_lookup(lookup(&[base[0], base[1], ("SMTP_TIMEOUT_SECS", "999")])).is_err());
    }

    #[test]
    fn debug_never_prints_the_password() {
        let c = MailConfig::from_lookup(lookup(&[
            ("SMTP_HOST", "smtp.example.com"),
            ("SMTP_FROM", "no-reply@example.com"),
            ("SMTP_USERNAME", "apikey"),
            ("SMTP_PASSWORD", "sangat-rahasia"),
        ]))
        .unwrap()
        .unwrap();
        let shown = format!("{c:?}");
        assert!(!shown.contains("sangat-rahasia") && shown.contains("<redacted>"));
    }

    #[test]
    fn builds_text_and_html_alternatives_and_refuses_header_injection() {
        let from: Mailbox = "MejaQ <no-reply@example.com>".parse().unwrap();
        let email = EmailMessage {
            to: "kasir@warung.id".into(),
            subject: "Atur ulang kata sandi".into(),
            text: "Buka tautan ini".into(),
            html: Some("<p>Buka tautan ini</p>".into()),
        };
        let raw = String::from_utf8(build_message(&from, &email).unwrap().formatted()).unwrap();
        assert!(raw.contains("multipart/alternative") && raw.contains("text/plain") && raw.contains("text/html"));
        assert!(raw.contains("To: kasir@warung.id"));

        let injected = EmailMessage { subject: "Halo\r\nBcc: korban@example.com".into(), ..email.clone() };
        assert!(build_message(&from, &injected).is_err());
        let bad_to = EmailMessage { to: "kasir@warung.id\r\nBcc: x@y.z".into(), ..email };
        assert!(build_message(&from, &bad_to).is_err());
    }
}
