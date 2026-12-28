//! Checking signed tokens that services such as Microsoft Teams and Google Chat send along, and signing our own.

use crate::api;
use crate::app::App;
use base64::prelude::{Engine as _, BASE64_URL_SAFE_NO_PAD};
use ring::signature::{RsaKeyPair, RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_SHA256};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The keys services publish, kept for a while.
#[derive(Default)]
pub struct Keys(Mutex<HashMap<String, (Value, Instant)>>);

async fn keys(app: &App, url: &str, fresh: bool) -> Result<Value, String> {
    if let Some((k, at)) = app.keys.0.lock().unwrap().get(url) {
        if at.elapsed() < Duration::from_secs(if fresh { 60 } else { 12 * 3600 }) {
            return Ok(k.clone());
        }
    }
    let parsed = reqwest::Url::parse(url).map_err(|_| "The address of the keys isn't valid.")?;
    let get = async {
        let res =
            app.http.pick(&parsed).get(parsed.clone()).timeout(Duration::from_secs(15)).send().await.map_err(|_| crate::Error::bad("The keys can't be fetched."))?;
        api::limited(api::ok(res).await?, 1 << 20).await
    };
    let list: Value = serde_json::from_slice(&get.await.map_err(|e| e.text)?).map_err(|_| "The keys can't be read.")?;
    app.keys.0.lock().unwrap().insert(url.into(), (list.clone(), Instant::now()));
    Ok(list)
}

/// Accepts a token only when it is for us, from the right sender, in date and correctly signed.
pub async fn check(app: &App, token: &str, issuer: &str, audience: &str, url: &str) -> Result<(), String> {
    let kid = claims(token, issuer, audience, crate::db::now())?;
    let mut list = keys(app, url, false).await?;
    if find(&list, &kid).is_none() {
        // Services change their keys now and then.
        list = keys(app, url, true).await?;
    }
    verify(token, find(&list, &kid).ok_or("The token was signed with an unknown key.")?)
}

fn find<'a>(list: &'a Value, kid: &str) -> Option<&'a Value> {
    list["keys"].as_array()?.iter().find(|k| k["kid"] == kid)
}

fn part(text: &str) -> Result<Vec<u8>, String> {
    BASE64_URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).map_err(|_| "The token is damaged.".to_string())
}

/// Checks everything but the signature. Returns the id of the key it was signed with.
fn claims(token: &str, issuer: &str, audience: &str, now: i64) -> Result<String, String> {
    let mut parts = token.split('.');
    let (Some(head), Some(body), Some(_), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else { return Err("The token is damaged.".into()) };
    let json = |s: &str| serde_json::from_slice::<Value>(&part(s)?).map_err(|_| "The token is damaged.".to_string());
    let (head, body) = (json(head)?, json(body)?);
    // Never let the token itself choose a weaker method.
    if head["alg"] != "RS256" {
        return Err("The token isn't signed the expected way.".into());
    }
    let aimed = match &body["aud"] {
        Value::Array(a) => a.iter().any(|x| x == audience),
        a => a == audience,
    };
    if body["iss"] != issuer || !aimed || audience.is_empty() {
        return Err("The token is meant for someone else.".into());
    }
    let slack = 300;
    if body["exp"].as_i64().is_none_or(|t| t + slack < now) || body["nbf"].as_i64().is_some_and(|t| t - slack > now) {
        return Err("The token has run out.".into());
    }
    Ok(head["kid"].as_str().unwrap_or("").to_string())
}

fn verify(token: &str, key: &Value) -> Result<(), String> {
    let (signed, signature) = token.rsplit_once('.').ok_or("The token is damaged.")?;
    let get = |k: &str| part(key[k].as_str().unwrap_or(""));
    let public = RsaPublicKeyComponents { n: get("n")?, e: get("e")? };
    public.verify(&RSA_PKCS1_2048_8192_SHA256, signed.as_bytes(), &part(signature)?).map_err(|_| "The token's signature is wrong.".to_string())
}

/// Writes a token with a private key (RS256). `kid` names the key, for services that know several.
pub fn sign(pem: &str, kid: &str, claims: &Value) -> crate::Result<String> {
    let wrong = || crate::Error::bad("The private key can't be read. It has to be an RSA key that begins with -----BEGIN PRIVATE KEY-----.");
    let old = pem.contains("BEGIN RSA PRIVATE KEY");
    let inner = pem.split("-----").nth(2).ok_or_else(wrong)?;
    // Keys inside JSON or on one line have their line breaks written out.
    let inner: String = inner.replace("\\n", "").chars().filter(|c| !c.is_whitespace()).collect();
    let der = base64::prelude::BASE64_STANDARD.decode(inner).map_err(|_| wrong())?;
    let key = if old { RsaKeyPair::from_der(&der) } else { RsaKeyPair::from_pkcs8(&der) }.map_err(|_| wrong())?;
    let mut head = json!({ "alg": "RS256", "typ": "JWT" });
    if !kid.is_empty() {
        head["kid"] = kid.into();
    }
    let text = format!("{}.{}", BASE64_URL_SAFE_NO_PAD.encode(head.to_string()), BASE64_URL_SAFE_NO_PAD.encode(claims.to_string()));
    let mut out = vec![0; key.public().modulus_len()];
    key.sign(&RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), text.as_bytes(), &mut out).map_err(|_| wrong())?;
    Ok(format!("{text}.{}", BASE64_URL_SAFE_NO_PAD.encode(out)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // From RFC 7515, appendix A.2.
    const TOKEN: &str = "eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiJqb2UiLA0KICJleHAiOjEzMDA4MTkzODAsDQogImh0dHA6Ly9leGFtcGxlLmNvbS9pc19yb290Ijp0cnVlfQ.cC4hiUPoj9Eetdgtv3hF80EGrhuB__dzERat0XF9g2VtQgr9PJbu3XOiZj5RZmh7AAuHIm4Bh-0Qc_lF5YKt_O8W2Fp5jujGbds9uJdbF9CUAr7t1dnZcAcQjbKBYNX4BAynRFdiuB--f_nZLgrnbyTyWzO75vRK5h6xBArLIARNPvkSjtQBMHlb1L07Qe7K0GarZRmB_eSN9383LcOLn6_dO--xi12jzDwusC-eOkHWEsqtFZESc6BfI7noOPqvhJ1phCnvWh6IeYI2w9QOYEUipUTI8np6LbgGY9Fs98rqVt5AXLIhWkWywlVmtVrBp0igcN_IoypGlUPQGe77Rw";

    const N: &str = "ofgWCuLjybRlzo0tZWJjNiuSfb4p4fAkd_wWJcyQoTbji9k0l8W26mPddxHmfHQp-Vaw-4qPCJrcS2mJPMEzP1Pt0Bm4d4QlL-yRT-SFd2lZS-pCgNMsD1W_YpRPEwOWvG6b32690r2jZ47soMZo9wGzjb_7OMg0LOL-bSf63kpaSHSXndS5z5rexMdbBYUsLA9e-KXBdQOS-UTo7WTBEMa2R2CapHg665xsmtdVMTBQY4uDZlxvb3qCo5ZwKh9kG4LT6_I5IhlJH7aGhyxXFvUK-DWNmoudF8NAco9_h9iaGNj8q2ethFkMLs91kzk2PAcDTW9gb54h4FRWyuXpoQ";
    /// The other numbers of that example's private key.
    const REST: [&str; 6] = [
        "Eq5xpGnNCivDflJsRQBXHx1hdR1k6Ulwe2JZD50LpXyWPEAeP88vLNO97IjlA7_GQ5sLKMgvfTeXZx9SE-7YwVol2NXOoAJe46sui395IW_GO-pWJ1O0BkTGoVEn2bKVRUCgu-GjBVaYLU6f3l9kJfFNS3E0QbVdxzubSu3Mkqzjkn439X0M_V51gfpRLI9JYanrC4D4qAdGcopV_0ZHHzQlBjudU2QvXt4ehNYTCBr6XCLQUShb1juUO1ZdiYoFaFQT5Tw8bGUl_x_jTj3ccPDVZFD9pIuhLhBOneufuBiB4cS98l2SR_RQyGWSeWjnczT0QU91p1DhOVRuOopznQ",
        "4BzEEOtIpmVdVEZNCqS7baC4crd0pqnRH_5IB3jw3bcxGn6QLvnEtfdUdiYrqBdss1l58BQ3KhooKeQTa9AB0Hw_Py5PJdTJNPY8cQn7ouZ2KKDcmnPGBY5t7yLc1QlQ5xHdwW1VhvKn-nXqhJTBgIPgtldC-KDV5z-y2XDwGUc",
        "uQPEfgmVtjL0Uyyx88GZFF1fOunH3-7cepKmtH4pxhtCoHqpWmT8YAmZxaewHgHAjLYsp1ZSe7zFYHj7C6ul7TjeLQeZD_YwD66t62wDmpe_HlB-TnBA-njbglfIsRLtXlnDzQkv5dTltRJ11BKBBypeeF6689rjcJIDEz9RWdc",
        "BwKfV3Akq5_MFZDFZCnW-wzl-CCo83WoZvnLQwCTeDv8uzluRSnm71I3QCLdhrqE2e9YkxvuxdBfpT_PI7Yz-FOKnu1R6HsJeDCjn12Sk3vmAktV2zb34MCdy7cpdTh_YVr7tss2u6vneTwrA86rZtu5Mbr1C1XsmvkxHQAdYo0",
        "h_96-mK1R_7glhsum81dZxjTnYynPbZpHziZjeeHcXYsXaaMwkOlODsWa7I9xXDoRwbKgB719rrmI2oKr6N3Do9U0ajaHF-NKJnwgjMd2w9cjz3_-kyNlxAr2v4IKhGNpmM5iIgOS1VZnOZ68m6_pbLBSp3nssTdlqvd0tIiTHU",
        "IYd7DHOhrWvxkwPQsRM2tOgrjbcrfvtQJipd-DlcxyVuuM9sQLdgjVk2oy26F0EmpScGLq2MowX7fhd_QJQ3ydy5cY7YIBi87w93IKLEdfnbJtoOPLUW0ITrJReOgo1cq9SbsxYawBgfp_gh6A5603k2-ZQwVK0JKSHuLFkuQ3U",
    ];

    /// The example key as services hand out keys: the usual form, or the older one.
    pub(crate) fn pem(old: bool) -> String {
        fn der(tag: u8, body: &[u8]) -> Vec<u8> {
            let long = body.len().to_be_bytes().into_iter().skip_while(|b| *b == 0).collect::<Vec<u8>>();
            let head = if body.len() < 128 { vec![tag, body.len() as u8] } else { [vec![tag, 0x80 | long.len() as u8], long].concat() };
            [head, body.to_vec()].concat()
        }
        let number = |s: &str| {
            let b = part(s).unwrap();
            der(2, &if b[0] > 127 { [vec![0], b].concat() } else { b })
        };
        let rsa = der(0x30, &["AA", N, "AQAB"].iter().chain(&REST).flat_map(|n| number(n)).collect::<Vec<u8>>());
        let kind = [0x30, 0x0d, 0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01, 0x05, 0x00];
        let whole = if old { rsa } else { der(0x30, &[number("AA"), kind.to_vec(), der(4, &rsa)].concat()) };
        let name = if old { "RSA PRIVATE KEY" } else { "PRIVATE KEY" };
        let lines: Vec<String> = base64::prelude::BASE64_STANDARD.encode(whole).as_bytes().chunks(64).map(|l| String::from_utf8_lossy(l).into_owned()).collect();
        format!("-----BEGIN {name}-----\n{}\n-----END {name}-----\n", lines.join("\n"))
    }

    pub(crate) fn known(token: &str) -> bool {
        verify(token, &json!({ "e": "AQAB", "n": N })).is_ok()
    }

    #[test]
    fn our_own_tokens() {
        for old in [false, true] {
            let token = sign(&pem(old), "k1", &json!({ "iss": "me", "aud": "you", "exp": 2000 })).unwrap();
            assert!(known(&token) && !known(&token.replace('.', "A.")));
            assert_eq!(claims(&token, "me", "you", 1000).as_deref(), Ok("k1"));
        }
        // From a settings field, where the line breaks are written out or gone.
        assert!(sign(&pem(false).replace('\n', "\\n"), "", &json!({})).is_ok() && sign(&pem(false).replace('\n', " "), "", &json!({})).is_ok());
        assert!(sign("nonsense", "", &json!({})).is_err() && sign(&pem(false).replace("MII", "AAA"), "", &json!({})).is_err());
    }

    #[test]
    fn a_known_signature() {
        let key = json!({ "e": "AQAB", "n": N });
        assert_eq!(verify(TOKEN, &key), Ok(()));
        assert!(verify(&TOKEN.replace("cC4h", "cC4i"), &key).is_err());
    }

    #[test]
    fn tokens_for_others_are_refused() {
        let make = |head: Value, body: Value| format!("{}.{}.x", BASE64_URL_SAFE_NO_PAD.encode(head.to_string()), BASE64_URL_SAFE_NO_PAD.encode(body.to_string()));
        let body = json!({ "iss": "https://api.botframework.com", "aud": "app", "exp": 2000 });
        let ok = make(json!({ "alg": "RS256", "kid": "k1" }), body.clone());
        assert_eq!(claims(&ok, "https://api.botframework.com", "app", 1000).as_deref(), Ok("k1"));
        assert!(claims(&ok, "https://api.botframework.com", "other", 1000).is_err());
        assert!(claims(&ok, "someone", "app", 1000).is_err());
        assert!(claims(&ok, "https://api.botframework.com", "app", 9000).is_err());
        assert!(claims(&make(json!({ "alg": "none" }), body), "https://api.botframework.com", "app", 1000).is_err());
    }
}
