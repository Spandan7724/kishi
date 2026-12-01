use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use base64::Engine;
use serde_json::json;

use super::*;
use crate::auth::keys::MemoryStore;
use crate::testutil::{MockServer, Reply, isolate, parse_query};

const PK8: &[u8] = include_bytes!("../../../tests/fixtures/test-rsa.pk8");
const JWKS: &str = include_str!("../../../tests/fixtures/test-jwks.json");

fn sign(claims: &Value) -> String {
    let key = ring::signature::RsaKeyPair::from_pkcs8(PK8).unwrap();
    let header = B64.encode(json!({"alg": "RS256", "kid": "test-key", "typ": "JWT"}).to_string());
    let body = B64.encode(claims.to_string());
    let input = format!("{header}.{body}");
    let mut sig = vec![0; key.public().modulus_len()];
    key.sign(&ring::signature::RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), input.as_bytes(), &mut sig).unwrap();
    format!("{input}.{}", B64.encode(sig))
}

struct Mock {
    server: MockServer,
    nonce: Arc<Mutex<String>>,
}

const ISSUED: &str = "oaiapp_test123";

fn mock() -> Mock {
    let nonce: Arc<Mutex<String>> = Arc::default();
    let n2 = nonce.clone();
    let base_cell: Arc<Mutex<String>> = Arc::default();
    let b2 = base_cell.clone();
    let server = MockServer::start(move |req, n| {
        let base = b2.lock().unwrap().clone();
        match req.path.as_str() {
            "/.well-known/openid-configuration" => Reply::json(
                200,
                &json!({"issuer": ISSUER, "jwks_uri": format!("{base}/jwks"), "revocation_endpoint": format!("{base}/revoke")}).to_string(),
            ),
            "/jwks" => Reply::json(200, JWKS),
            "/api/accounts/oauth/token" => {
                let form: std::collections::HashMap<_, _> = req.form().into_iter().collect();
                assert_eq!(form["client_id"], ISSUED, "token requests use the issued client id");
                assert_eq!(form["resource"], RESOURCE);
                assert!(!form.contains_key("scope"), "refresh omits scope");
                match form["grant_type"].as_str() {
                    "authorization_code" => {
                        assert_eq!(form["code"], "the-code");
                        assert!(form["redirect_uri"].starts_with("http://127.0.0.1:"));
                        assert_eq!(form["code_verifier"].len(), 86);
                        let id = sign(&json!({"iss": ISSUER, "aud": ISSUED, "sub": "user-1", "email": "a@b.c",
                            "exp": now() + 3600, "nonce": *n2.lock().unwrap()}));
                        Reply::json(
                            200,
                            &json!({"access_token": "at-0", "refresh_token": "rt-0", "id_token": id,
                            "token_type": "Bearer", "expires_in": 3600, "scope": SCOPE})
                            .to_string(),
                        )
                    }
                    "refresh_token" => {
                        assert_eq!(form["refresh_token"], format!("rt-{}", n - 1), "the rotated refresh token is used");
                        Reply::json(
                            200,
                            &json!({"access_token": format!("at-{n}"), "refresh_token": format!("rt-{n}"),
                            "token_type": "Bearer", "expires_in": 3600, "scope": SCOPE})
                            .to_string(),
                        )
                    }
                    g => panic!("unexpected grant {g}"),
                }
            }
            "/revoke" => {
                let form: std::collections::HashMap<_, _> = req.form().into_iter().collect();
                assert_eq!(form["token_type_hint"], "refresh_token");
                assert_eq!(form["client_id"], ISSUED);
                Reply { status: 200, headers: vec![], chunks: vec![String::new()], gap: Default::default() }
            }
            p => panic!("unexpected path {p}"),
        }
    });
    *base_cell.lock().unwrap() = server.base.clone();
    Mock { server, nonce }
}

fn query_of(url: &str) -> std::collections::HashMap<String, String> {
    parse_query(url.split_once('?').unwrap().1).into_iter().collect()
}

#[test]
fn pkce_values() {
    let (v, c) = pkce();
    assert_eq!(v.len(), 86);
    assert!(v.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'));
    assert_eq!(c, B64.encode(Sha256::digest(v.as_bytes())));
    assert_eq!(c.len(), 43);
    assert_ne!(pkce().0, v);
}

#[test]
fn authorize_url_parameters() {
    isolate();
    let m = mock();
    let gpt = ChatGpt::with_issuer(Arc::new(MemoryStore::default()), &m.server.base, ISSUER);
    let a = gpt.begin(1455).unwrap();
    assert!(a.url.starts_with(&format!("{}/api/accounts/authorize?", m.server.base)));
    let q = query_of(&a.url);
    assert_eq!(q["response_type"], "code");
    assert_eq!(q["client_id"], "dynamic_agent_client");
    assert_eq!(q["agent_name_hint"], "kishi");
    assert_eq!(q["redirect_uri"], "http://127.0.0.1:1455/auth/callback");
    assert_eq!(q["scope"], "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct");
    assert_eq!(q["resource"], "https://api.openai.com/v1");
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["code_challenge"], B64.encode(Sha256::digest(a.verifier.as_bytes())));
    assert_eq!(q["state"], a.state);
    assert_eq!(q["nonce"], a.nonce);
    assert!(q["ext_agent_host_id"].starts_with("urn:uuid:"));
    assert!(!q.contains_key("id_token_hint"));
    assert!(!a.url.contains("localhost"));
    // the host id is stable
    assert_eq!(query_of(&gpt.begin(1455).unwrap().url)["ext_agent_host_id"], q["ext_agent_host_id"]);
}

#[test]
fn full_login_registration_refresh_and_revocation() {
    isolate();
    let m = mock();
    let store: Arc<MemoryStore> = Arc::default();
    let gpt = ChatGpt::with_issuer(store.clone(), &m.server.base, ISSUER);
    let nonce = m.nonce.clone();
    let open = move |url: &str| -> crate::Result<()> {
        let q = query_of(url);
        *nonce.lock().unwrap() = q["nonce"].clone();
        let redirect = q["redirect_uri"].clone();
        let state = q["state"].clone();
        // "The browser": follow the redirect with the issued client id.
        std::thread::spawn(move || {
            let hostport = redirect.trim_start_matches("http://").split('/').next().unwrap().to_string();
            let mut s = TcpStream::connect(&hostport).unwrap();
            write!(
                s,
                "GET /auth/callback?code=the-code&state={}&client_id={ISSUED}&scope=chatgpt.tokens.use.direct+email+offline_access+openid+profile+resource.invoke HTTP/1.1\r\nhost: {hostport}\r\n\r\n",
                crate::http::form_encode(&state)
            )
            .unwrap();
            let mut page = String::new();
            let _ = s.read_to_string(&mut page);
            assert!(page.contains("Signed in"));
        });
        Ok(())
    };
    unsafe { std::env::set_var("KISHI_CHATGPT_PORT", "18455") };
    let account = gpt.login(&open, &|_| {}, &AtomicBool::new(false)).unwrap();
    assert_eq!(account.sub, "user-1");
    let t = gpt.tokens().unwrap();
    assert_eq!(t.client_id, ISSUED, "the issued client id is stored");
    assert_eq!(t.access_token, "at-0");

    // A second sign-in reuses the issued client id with id_token_hint, without agent_name_hint.
    let q = query_of(&gpt.begin(1455).unwrap().url);
    assert_eq!(q["client_id"], ISSUED);
    assert_eq!(q["id_token_hint"], t.id_token);
    assert!(!q.contains_key("agent_name_hint"));

    // Fresh token: no refresh.
    assert_eq!(gpt.access_token().unwrap(), "at-0");
    // Expiring soon: refresh rotates both tokens, twice.
    let mut t2 = gpt.tokens().unwrap();
    t2.expires_at = now() + 10;
    gpt.save_tokens(&t2).unwrap();
    assert_eq!(gpt.access_token().unwrap(), "at-1");
    assert_eq!(gpt.tokens().unwrap().refresh_token, "rt-1");
    let mut t3 = gpt.tokens().unwrap();
    t3.expires_at = 0;
    gpt.save_tokens(&t3).unwrap();
    assert_eq!(gpt.access_token().unwrap(), "at-2");
    assert_eq!(gpt.tokens().unwrap().refresh_token, "rt-2");

    // Sign-out revokes the current refresh token and clears local tokens.
    assert_eq!(gpt.logout().unwrap(), None);
    assert!(gpt.tokens().is_none());
    let revoke = m.server.requests().into_iter().find(|r| r.path == "/revoke").unwrap();
    assert!(revoke.form().contains(&("token".into(), "rt-2".into())));
}

#[test]
fn id_token_checks() {
    isolate();
    let m = mock();
    let gpt = ChatGpt::with_issuer(Arc::new(MemoryStore::default()), &m.server.base, ISSUER);
    let good = json!({"iss": ISSUER, "aud": ISSUED, "sub": "u", "exp": now() + 100, "nonce": "n1"});
    assert!(gpt.validate_id_token(&sign(&good), ISSUED, Some("n1")).is_ok());
    let mut c = good.clone();
    c["iss"] = json!("https://evil.example");
    assert!(gpt.validate_id_token(&sign(&c), ISSUED, Some("n1")).unwrap_err().0.contains("issuer"));
    assert!(gpt.validate_id_token(&sign(&good), "other", Some("n1")).unwrap_err().0.contains("audience"));
    assert!(gpt.validate_id_token(&sign(&good), ISSUED, Some("n2")).unwrap_err().0.contains("nonce"));
    let mut c = good.clone();
    c["exp"] = json!(now() - 1000);
    assert!(gpt.validate_id_token(&sign(&c), ISSUED, Some("n1")).unwrap_err().0.contains("expired"));
    // tampered payload → signature fails
    let t = sign(&good);
    let parts: Vec<&str> = t.split('.').collect();
    let forged = format!(
        "{}.{}.{}",
        parts[0],
        B64.encode(json!({"iss": ISSUER, "aud": ISSUED, "sub": "admin", "exp": now() + 100, "nonce": "n1"}).to_string()),
        parts[2]
    );
    assert!(gpt.validate_id_token(&forged, ISSUED, Some("n1")).unwrap_err().0.contains("signature"));
}

#[test]
fn callback_state_mismatch_and_denial() {
    isolate();
    let m = mock();
    let gpt = ChatGpt::with_issuer(Arc::new(MemoryStore::default()), &m.server.base, ISSUER);
    let a = gpt.begin(1455).unwrap();
    let cb = Callback::parse("code=x&state=wrong&client_id=oaiapp_1");
    assert!(gpt.complete(&a, &cb).unwrap_err().0.contains("state"));
    let cb = Callback::parse("error=access_denied");
    assert_eq!(gpt.complete(&a, &cb).unwrap_err().0, "Sign-in was cancelled");
}
