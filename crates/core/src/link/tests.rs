use serde_json::{Value, json};

use super::*;

const PIN: &str = "2f36ba5c4168001334f949a3017a6baed7a31dafe106a0d5ac3f492eb1cebcad";
const UUID: &str = "00000000-0000-4000-8000-000000000001";

fn options(link: &str) -> Value {
    Value::Object(parse(link).unwrap_or_else(|error| panic!("{link}: {error}")).options().clone())
}

#[track_caller]
fn assert_fields(link: &str, expected: Value) {
    let options = options(link);
    for (field, value) in expected.as_object().unwrap() {
        assert_eq!(options.get(field).unwrap_or(&Value::Null), value, "{field} в {link}");
    }
}

mod hysteria2 {
    use super::*;

    #[test]
    fn example_from_requirements() {
        let link = format!("hysteria2://ПАРОЛЬ@203.0.113.10:443/?sni=www.youtube.com&pinSHA256={PIN}#Germany");
        assert_eq!(parse(&link).unwrap().name(), "Germany");
        assert_eq!(
            options(&link),
            json!({
                "type": "hysteria2", "server": "203.0.113.10", "port": 443,
                "password": "ПАРОЛЬ", "sni": "www.youtube.com", "fingerprint": PIN,
            })
        );
    }

    #[test]
    fn every_parameter() {
        let link = "hy2://user:p%40ss%3Aw%2Frd@[2001:db8::1]:20000-30000/?obfs=salamander&obfs-password=ob%20fs%26&\
                    sni=a.example&insecure=1&ech=AEb%2BDQBCAAAg&alpn=h3#%D0%93%D0%B5%D1%80%D0%BC%D0%B0%D0%BD%D0%B8%D1%8F%20%231";
        assert_eq!(parse(link).unwrap().name(), "Германия #1");
        assert_eq!(
            options(link),
            json!({
                "type": "hysteria2", "server": "2001:db8::1", "port": 20000, "ports": "20000-30000",
                "password": "user:p@ss:w/rd", "obfs": "salamander", "obfs-password": "ob fs&",
                "sni": "a.example", "skip-cert-verify": true, "alpn": ["h3"],
                "ech-opts": {"enable": true, "config": "AEb+DQBCAAAg"},
            })
        );
    }

    #[test]
    fn ports() {
        assert_fields("hy2://p@a.example", json!({"port": 443, "ports": null}));
        assert_fields("hy2://p@a.example:8443", json!({"port": 8443, "ports": null}));
        assert_fields("hy2://p@a.example:123,5000-6000", json!({"port": 123, "ports": "123,5000-6000"}));
        assert_fields("hy2://p@a.example:443?mport=5000-6000", json!({"port": 443, "ports": "5000-6000"}));
        for broken in ["0", "70000", "6000-5000", "1-", "abc", "443,x"] {
            assert_eq!(
                parse(&format!("hy2://p@a.example:{broken}")),
                Err(LinkError::Server(ServerError::BadPort)),
                "{broken}"
            );
        }
    }

    #[test]
    fn fingerprint_formats() {
        let colons: Vec<&str> = (0..PIN.len()).step_by(2).map(|start| &PIN[start..start + 2]).collect();
        for pin in [PIN.to_uppercase(), colons.join(":"), colons.join("-"), colons.join("%3A")] {
            assert_fields(&format!("hy2://p@a.example?pinSHA256={pin}"), json!({"fingerprint": PIN}));
        }
    }

    #[test]
    fn broken_protection_settings_are_errors() {
        let check = |query: &str| parse(&format!("hy2://p@a.example/?{query}")).unwrap_err();
        assert_eq!(check("pinSHA256=deadbeef"), LinkError::BadFingerprint);
        assert_eq!(check(&format!("pinSHA256={PIN}00")), LinkError::BadFingerprint);
        assert_eq!(check("ech=%3F%3F"), LinkError::BadEch);
        assert_eq!(check("obfs=unknown&obfs-password=x"), LinkError::UnsupportedObfuscation);
        assert_eq!(check("obfs=salamander"), LinkError::NoCredentials);
    }

    #[test]
    fn insecure_is_off_unless_requested() {
        assert_fields("hy2://p@a.example?insecure=0", json!({"skip-cert-verify": null}));
        assert_fields("hy2://p@a.example?insecure=true", json!({"skip-cert-verify": true}));
    }

    #[test]
    fn password_is_required() {
        assert_eq!(parse("hy2://a.example:443"), Err(LinkError::NoCredentials));
    }
}

mod vless {
    use super::*;

    #[test]
    fn reality() {
        let link = format!(
            "vless://{UUID}@a.example:443?type=tcp&encryption=none&security=reality&pbk=KEY&fp=firefox&sni=b.example&sid=0123&spx=%2F&flow=xtls-rprx-vision#R"
        );
        assert_eq!(
            options(&link),
            json!({
                "type": "vless", "server": "a.example", "port": 443, "uuid": UUID, "udp": true, "xudp": true,
                "tls": true, "servername": "b.example", "client-fingerprint": "firefox", "encryption": "none",
                "flow": "xtls-rprx-vision", "reality-opts": {"public-key": "KEY", "short-id": "0123"},
            })
        );
    }

    #[test]
    fn reality_without_key() {
        assert_eq!(parse(&format!("vless://{UUID}@a.example:443?security=reality")), Err(LinkError::NoCredentials));
    }

    #[test]
    fn websocket_with_early_data_in_path() {
        assert_fields(
            &format!("vless://{UUID}@a.example:443?type=ws&security=tls&host=h.example&path=%2Fws%3Fed%3D2048%26x%3D1"),
            json!({"tls": true, "network": "ws", "ws-opts": {
                "path": "/ws?x=1", "max-early-data": 2048, "early-data-header-name": "Sec-WebSocket-Protocol",
                "headers": {"Host": "h.example", "User-Agent": options(&format!(
                    "vless://{UUID}@a.example:1?type=ws"))["ws-opts"]["headers"]["User-Agent"]},
            }}),
        );
    }

    #[test]
    fn other_transports() {
        let link = |query: &str| format!("vless://{UUID}@a.example:443?{query}");
        assert_fields(
            &link("type=grpc&serviceName=svc"),
            json!({"network": "grpc", "grpc-opts": {"grpc-service-name": "svc"}}),
        );
        assert_fields(
            &link("type=http&path=/p&host=h1,h2"),
            json!({"network": "h2", "h2-opts": {"path": "/p", "host": ["h1", "h2"]}}),
        );
        assert_fields(
            &link("type=tcp&headerType=http&host=h1"),
            json!({"network": "http", "http-opts": {"path": ["/"], "headers": {"Host": ["h1"]}}}),
        );
        assert_eq!(options(&link("type=httpupgrade&path=/u"))["ws-opts"]["v2ray-http-upgrade"], true);
        assert_eq!(parse(&link("type=kcp")), Err(LinkError::UnsupportedTransport));
    }

    #[test]
    fn xhttp_with_extra() {
        let extra = json!({
            "xPaddingBytes": "100-1000", "scMaxEachPostBytes": 1000000, "noGRPCHeader": false, "sessionKey": "",
            "xmux": {"maxConcurrency": "16-32", "hKeepAlivePeriod": 0},
            "downloadSettings": {
                "address": "d.example", "port": 443, "security": "reality",
                "realitySettings": {"serverName": "s.example", "publicKey": "K", "shortId": "01"},
                "xhttpSettings": {"path": "/d"},
            },
        });
        let extra =
            percent_encoding::utf8_percent_encode(&extra.to_string(), percent_encoding::NON_ALPHANUMERIC).to_string();
        assert_fields(
            &format!("vless://{UUID}@a.example:443?type=xhttp&path=/x&mode=packet-up&extra={extra}"),
            json!({"network": "xhttp", "xhttp-opts": {
                "path": "/x", "mode": "packet-up", "x-padding-bytes": "100-1000", "no-grpc-header": false,
                "sc-max-each-post-bytes": 1000000,
                "reuse-settings": {"max-concurrency": "16-32", "h-keep-alive-period": 0},
                "download-settings": {
                    "server": "d.example", "port": 443, "tls": true, "servername": "s.example", "path": "/d",
                    "reality-opts": {"public-key": "K", "short-id": "01"},
                },
            }}),
        );
    }

    #[test]
    fn address_in_base64() {
        let address = base64::engine::general_purpose::STANDARD_NO_PAD.encode(format!("{UUID}@a.example:8443"));
        assert_fields(
            &format!("vless://{address}?security=tls#N"),
            json!({"server": "a.example", "port": 8443, "uuid": UUID}),
        );
    }
}

mod vmess {
    use super::*;

    fn link(fields: Value) -> String {
        format!("vmess://{}", base64::engine::general_purpose::STANDARD.encode(fields.to_string()))
    }

    #[test]
    fn v2rayn_format() {
        let link = link(json!({
            "v": "2", "ps": "Имя", "add": "a.example", "port": "443", "id": UUID, "aid": "0", "scy": "auto",
            "net": "ws", "type": "none", "host": "h.example", "path": "/vm", "tls": "tls", "sni": "s.example", "alpn": "h2,http/1.1",
        }));
        assert_eq!(parse(&link).unwrap().name(), "Имя");
        assert_fields(
            &link,
            json!({"port": 443, "uuid": UUID, "alterId": 0, "cipher": "auto", "tls": true, "servername": "s.example",
                   "alpn": ["h2", "http/1.1"], "network": "ws"}),
        );
    }

    #[test]
    fn numbers_and_missing_fields() {
        let link = link(json!({"ps": "", "add": "a.example", "port": 80, "id": UUID, "aid": 2, "tls": ""}));
        assert_eq!(parse(&link).unwrap().name(), "a.example");
        assert_fields(&link, json!({"port": 80, "alterId": 2, "tls": null, "network": null}));
    }

    #[test]
    fn xray_format() {
        assert_fields(
            &format!("vmess://{UUID}@a.example:443?security=tls&sni=s.example&type=grpc&serviceName=g#N"),
            json!({"type": "vmess", "uuid": UUID, "tls": true, "servername": "s.example", "cipher": "auto", "network": "grpc"}),
        );
    }

    #[test]
    fn garbage() {
        assert!(parse("vmess://AAAA").is_err());
        assert!(parse(&link(json!({"add": "a.example", "port": 1}))).is_err());
    }
}

#[test]
fn trojan() {
    assert_fields(
        "trojan://tro%3Ajan%20pass@a.example:443?sni=s.example&allowInsecure=1&type=ws&path=/w#T",
        json!({"type": "trojan", "password": "tro:jan pass", "sni": "s.example", "skip-cert-verify": true,
               "network": "ws", "udp": true, "client-fingerprint": "chrome"}),
    );
    assert_eq!(parse("trojan://a.example:443"), Err(LinkError::NoCredentials));
    assert_eq!(parse("trojan://p@a.example"), Err(LinkError::Server(ServerError::BadPort)));
}

#[test]
fn tuic() {
    assert_fields(
        &format!(
            "tuic://{UUID}:pa%3Ass@a.example:443?congestion_control=bbr&udp_relay_mode=native&alpn=h3&sni=s.example&allow_insecure=1#T"
        ),
        json!({"uuid": UUID, "password": "pa:ss", "congestion-controller": "bbr", "udp-relay-mode": "native",
               "alpn": ["h3"], "sni": "s.example", "skip-cert-verify": true}),
    );
    assert_fields("tuic://TOKEN@a.example:443", json!({"token": "TOKEN", "uuid": null}));
}

mod shadowsocks {
    use super::*;
    use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};

    #[test]
    fn every_way_to_write_credentials() {
        let expected = json!({"server": "a.example", "port": 8388, "cipher": "aes-256-gcm", "password": "ss:pa/ss@#"});
        let pair = "aes-256-gcm:ss:pa/ss@#";
        assert_fields(&format!("ss://{}@a.example:8388#N", URL_SAFE_NO_PAD.encode(pair)), expected.clone());
        assert_fields(
            &format!("ss://{}@a.example:8388/?x=1#N", STANDARD.encode(pair).replace('=', "%3D")),
            expected.clone(),
        );
        assert_fields(&format!("ss://{}#N", STANDARD.encode(format!("{pair}@a.example:8388"))), expected);
    }

    #[test]
    fn cipher_2022() {
        assert_fields(
            "ss://2022-blake3-aes-256-gcm:KEY1%2F%2B%3D%3AKEY2%3D@a.example:8388#N",
            json!({"cipher": "2022-blake3-aes-256-gcm", "password": "KEY1/+=:KEY2="}),
        );
    }

    #[test]
    fn plugins() {
        let link = |plugin: &str| format!("ss://YTpi@a.example:1/?plugin={plugin}");
        assert_fields(
            &link("obfs-local%3Bobfs%3Dtls%3Bobfs-host%3Dh.example"),
            json!({"plugin": "obfs", "plugin-opts": {"mode": "tls", "host": "h.example"}}),
        );
        assert_fields(
            &link("v2ray-plugin%3Btls%3Bhost%3Dh.example%3Bpath%3D%2Fp"),
            json!({"plugin": "v2ray-plugin", "plugin-opts": {"mode": "websocket", "tls": true, "host": "h.example", "path": "/p"}}),
        );
        assert_eq!(parse(&link("unknown")), Err(LinkError::UnsupportedObfuscation));
    }
}

#[test]
fn ech_from_dns() {
    assert_eq!(
        options(&format!(
            "vless://{UUID}@a.example:443?security=tls&ech=b.example%2Bhttps%3A%2F%2F1.1.1.1%2Fdns-query"
        ))["ech-opts"],
        json!({"enable": true, "query-server-name": "b.example"})
    );
}

#[test]
fn not_links() {
    for text in ["", "://", "hy2:/a", "socks5://a:1", "https://example.com"] {
        assert_eq!(find(text), None, "{text}");
        assert!(parse(text).is_err(), "{text}");
    }
    assert!(parse("hy2://").is_err());
    assert!(parse("hy2://p@[2001:db8::1").is_err());
}
