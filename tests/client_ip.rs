//! Penentuan IP klien di balik reverse proxy (`ClientIpConfig`) tanpa bisa dipalsukan via header.

use std::net::{IpAddr, SocketAddr};

use axum::{
    body::Body,
    extract::ConnectInfo,
    http::{HeaderValue, Request},
};
use rakit_be_rust::prelude::*;

fn request(headers: &[(&str, &str)], peer: Option<&str>) -> Request<Body> {
    let mut req = Request::builder().uri("/ping");
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let mut req = req.body(Body::empty()).unwrap();
    if let Some(peer) = peer {
        req.extensions_mut()
            .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
    }
    req
}

fn xff(value: &str) -> Request<Body> {
    request(&[("x-forwarded-for", value)], None)
}

fn ip(raw: &str) -> Option<IpAddr> {
    Some(raw.parse().unwrap())
}

#[test]
fn client_controlled_left_entries_are_ignored_behind_one_proxy() {
    let one = ClientIpConfig::default();
    assert_eq!(one, ClientIpConfig::behind_proxies(1));

    // Nginx `$proxy_add_x_forwarded_for`: "<isi dari klien>, <$remote_addr>".
    let spoofed = xff("6.6.6.6, 7.7.7.7, 203.0.113.7");
    assert_eq!(one.resolve(&spoofed), ip("203.0.113.7"));
    assert_eq!(extract_client_ip(&spoofed), "203.0.113.7");

    assert_eq!(one.resolve(&xff("203.0.113.7")), ip("203.0.113.7"));
}

#[test]
fn more_hops_take_the_matching_entry_from_the_right() {
    let chain = xff("6.6.6.6, 198.51.100.4, 10.0.0.2");
    assert_eq!(ClientIpConfig::behind_proxies(2).resolve(&chain), ip("198.51.100.4"));
    assert_eq!(ClientIpConfig::behind_proxies(3).resolve(&chain), ip("6.6.6.6"));

    // Rantai lebih pendek dari jumlah proxy: entri paling kiri (ditambahkan proxy pertama).
    let short = xff("198.51.100.4, 10.0.0.2");
    assert_eq!(ClientIpConfig::behind_proxies(5).resolve(&short), ip("198.51.100.4"));
}

#[test]
fn header_lines_form_one_chain_and_empty_entries_are_skipped() {
    let lines = request(
        &[("x-forwarded-for", "6.6.6.6"), ("x-forwarded-for", "203.0.113.7")],
        None,
    );
    assert_eq!(ClientIpConfig::behind_proxies(1).resolve(&lines), ip("203.0.113.7"));
    assert_eq!(ClientIpConfig::behind_proxies(2).resolve(&lines), ip("6.6.6.6"));

    let gaps = xff("6.6.6.6,, 203.0.113.7 , ,");
    assert_eq!(ClientIpConfig::default().resolve(&gaps), ip("203.0.113.7"));
}

#[test]
fn addresses_with_ports_brackets_and_mapped_ipv4_are_normalized() {
    let cfg = ClientIpConfig::default();
    assert_eq!(cfg.resolve(&xff("203.0.113.7:51000")), ip("203.0.113.7"));
    assert_eq!(cfg.resolve(&xff("2001:db8::7")), ip("2001:db8::7"));
    assert_eq!(cfg.resolve(&xff("[2001:db8::7]")), ip("2001:db8::7"));
    assert_eq!(cfg.resolve(&xff("[2001:db8::7]:443")), ip("2001:db8::7"));
    assert_eq!(cfg.resolve(&xff("::ffff:203.0.113.7")), ip("203.0.113.7"));
    assert_eq!(cfg.client_ip(&xff("2001:DB8:0::7")), "2001:db8::7");
}

#[test]
fn invalid_entries_never_become_a_key_and_fall_back_in_order() {
    let cfg = ClientIpConfig::default();

    let real_ip = request(&[("x-forwarded-for", "bukan-ip"), ("x-real-ip", "198.51.100.9")], None);
    assert_eq!(cfg.resolve(&real_ip), ip("198.51.100.9"));

    let only_real_ip = request(&[("x-real-ip", " 198.51.100.9 ")], None);
    assert_eq!(cfg.resolve(&only_real_ip), ip("198.51.100.9"));

    let peer = request(&[("x-forwarded-for", "bukan-ip")], Some("192.0.2.1:5555"));
    assert_eq!(cfg.resolve(&peer), ip("192.0.2.1"));

    let nothing = xff(&"x".repeat(10_000));
    assert_eq!(cfg.resolve(&nothing), None);
    assert_eq!(cfg.client_ip(&nothing), UNKNOWN_CLIENT_IP);
    assert_eq!(cfg.client_ip(&request(&[], None)), "unknown");
}

#[test]
fn non_utf8_client_part_does_not_hide_the_proxy_entry() {
    let mut req = request(&[], None);
    req.headers_mut().insert(
        "x-forwarded-for",
        HeaderValue::from_bytes(b"\xff\xfe, 203.0.113.7").unwrap(),
    );
    assert_eq!(ClientIpConfig::default().resolve(&req), ip("203.0.113.7"));
}

#[test]
fn direct_mode_ignores_proxy_headers() {
    let direct = ClientIpConfig::direct();
    let req = request(
        &[("x-forwarded-for", "203.0.113.7"), ("x-real-ip", "203.0.113.8")],
        Some("[::ffff:192.0.2.1]:5555"),
    );
    assert_eq!(direct.resolve(&req), ip("192.0.2.1"));

    let no_peer = request(&[("x-forwarded-for", "203.0.113.7")], None);
    assert_eq!(direct.resolve(&no_peer), None);
}

#[test]
fn trusted_proxy_hops_env_value_is_validated() {
    assert_eq!(TRUSTED_PROXY_HOPS_ENV, "TRUSTED_PROXY_HOPS");
    assert_eq!(ClientIpConfig::parse_hops(None).unwrap(), ClientIpConfig::default());
    assert_eq!(ClientIpConfig::parse_hops(Some("  ")).unwrap(), ClientIpConfig::default());
    assert_eq!(ClientIpConfig::parse_hops(Some("0")).unwrap(), ClientIpConfig::direct());
    assert_eq!(
        ClientIpConfig::parse_hops(Some(" 2 ")).unwrap(),
        ClientIpConfig::behind_proxies(2)
    );
    assert_eq!(
        ClientIpConfig::parse_hops(Some(&MAX_TRUSTED_PROXY_HOPS.to_string())).unwrap(),
        ClientIpConfig::behind_proxies(MAX_TRUSTED_PROXY_HOPS)
    );
    for bad in ["11", "-1", "satu", "1.5"] {
        assert!(ClientIpConfig::parse_hops(Some(bad)).is_err(), "{bad}");
    }
}
