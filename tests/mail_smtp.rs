//! Integration test fitur `mail` terhadap penangkap SMTP lokal (Mailpit).
//! Butuh `TEST_SMTP_HOST` (+ `TEST_SMTP_PORT`, default 1025) dan `TEST_MAILPIT_URL` untuk API-nya.
#![cfg(all(feature = "mail", feature = "storage"))]

use std::{env, time::Duration};

use rakit_be_rust::prelude::*;
use uuid::Uuid;

fn smtp_config() -> Option<(MailConfig, String)> {
    let host = env::var("TEST_SMTP_HOST").ok()?;
    let api = env::var("TEST_MAILPIT_URL").ok()?;
    let port = env::var("TEST_SMTP_PORT").unwrap_or_else(|_| "1025".into());
    let config = MailConfig::from_lookup(|key| match key {
        "SMTP_HOST" => Some(host.clone()),
        "SMTP_PORT" => Some(port.clone()),
        "SMTP_SECURITY" => Some("none".into()),
        "SMTP_FROM" => Some("Rakit Test <no-reply@rakit.test>".into()),
        _ => None,
    })
    .expect("valid config")
    .expect("configured");
    Some((config, api))
}

#[tokio::test]
async fn sends_multipart_email_through_smtp_live() {
    let Some((config, api)) = smtp_config() else {
        eprintln!("SKIP: set TEST_SMTP_HOST & TEST_MAILPIT_URL untuk test SMTP live");
        return;
    };
    let mailer = Mailer::new(&config).expect("mailer");
    mailer.ping().await.expect("smtp reachable");

    let marker = Uuid::now_v7().simple().to_string();
    let to = format!("kasir-{marker}@warung.test");
    mailer
        .send(&EmailMessage {
            to: to.clone(),
            subject: format!("Atur ulang kata sandi {marker}"),
            text: format!("Tautan: https://app.test/reset?t={marker}"),
            html: Some(format!("<p><a href=\"https://app.test/reset?t={marker}\">Atur ulang</a></p>")),
        })
        .await
        .expect("sent");

    let client = reqwest::Client::new();
    let mut found = serde_json::Value::Null;
    for _ in 0..20 {
        let body = client
            .get(format!("{api}/api/v1/search?query=to:{to}"))
            .send()
            .await
            .expect("mailpit api")
            .text()
            .await
            .expect("body");
        let res: serde_json::Value = serde_json::from_str(&body).expect("json");
        if res["messages_count"].as_u64().unwrap_or(0) > 0 {
            found = res["messages"][0].clone();
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(found["Subject"], format!("Atur ulang kata sandi {marker}"));
    assert_eq!(found["From"]["Address"], "no-reply@rakit.test");
    assert_eq!(found["To"][0]["Address"], to.as_str());

    let id = found["ID"].as_str().expect("id").to_string();
    let body = client
        .get(format!("{api}/api/v1/message/{id}"))
        .send()
        .await
        .expect("detail")
        .text()
        .await
        .expect("body");
    let detail: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert!(detail["Text"].as_str().unwrap_or_default().contains(&marker));
    assert!(detail["HTML"].as_str().unwrap_or_default().contains("<a href="));

    let _ = client
        .delete(format!("{api}/api/v1/messages"))
        .header("content-type", "application/json")
        .body(serde_json::json!({ "IDs": [id] }).to_string())
        .send()
        .await;

    // Alamat dengan header sisipan tidak pernah sampai ke SMTP.
    let err = mailer
        .send(&EmailMessage {
            to: "a@b.test\r\nBcc: korban@example.com".into(),
            subject: "x".into(),
            text: "x".into(),
            html: None,
        })
        .await;
    assert!(err.is_err());
}
