//! Compatibility tests against MuleSoft's Secure Properties Tool.
//! The fixtures in tests/fixtures/secure/ were produced by `secure-properties-tool-j17.jar`
//! (mule-secure-configuration-property-module 1.2.7).

use super::*;
use serde_json::Value;

const VECTORS: &str = include_str!("../../tests/fixtures/secure/vectors.json");
const FILES: &str = include_str!("../../tests/fixtures/secure/files.json");

fn alg(s: &str) -> Algorithm {
    serde_json::from_value(Value::String(s.into())).unwrap()
}
fn mode(s: &str) -> Mode {
    serde_json::from_value(Value::String(s.into())).unwrap()
}
fn opts(v: &Value, random_iv: bool) -> Options {
    Options { algorithm: alg(v["alg"].as_str().unwrap()), mode: mode(v["mode"].as_str().unwrap()), key: v["key"].as_str().unwrap().into(), random_iv }
}

/// Without a random IV the output is deterministic: every jar vector must match byte for byte.
#[test]
fn fixed_iv_matches_jar_exactly() {
    let all: Value = serde_json::from_str(VECTORS).unwrap();
    let vectors = all["fixed"].as_array().unwrap();
    assert!(vectors.len() >= 180);
    for v in vectors {
        let o = opts(v, false);
        let plain = v["plain"].as_str().unwrap();
        let jar = v["cipher"].as_str().unwrap();
        assert_eq!(encrypt_value(&o, plain).unwrap(), jar, "encrypt {} {} key={:?} plain={:?}", v["alg"], v["mode"], o.key, plain);
        assert_eq!(decrypt_value(&o, jar).unwrap(), plain, "decrypt {} {} key={:?}", v["alg"], v["mode"], o.key);
    }
}

/// With a random IV every output differs, so: Rust must decrypt what the jar encrypted.
#[test]
fn decrypts_jar_random_iv_values() {
    let all: Value = serde_json::from_str(VECTORS).unwrap();
    for v in all["random"].as_array().unwrap() {
        let o = opts(v, true);
        assert_eq!(decrypt_value(&o, v["cipher"].as_str().unwrap()).unwrap(), v["plain"].as_str().unwrap(), "{} {} key={:?}", v["alg"], v["mode"], o.key);
    }
}

#[test]
fn random_iv_round_trips_and_differs() {
    for (a, key) in [("AES", "MySecretKey12345"), ("Blowfish", "BlowfishKey-123456"), ("DES", "DESkey12"), ("DESede", "TripleDESKeyIs24Chars!!!"), ("RC2", "RC2-Key-0123456789")] {
        for m in ["CBC", "CFB", "OFB", "ECB"] {
            let o = Options { algorithm: alg(a), mode: mode(m), key: key.into(), random_iv: true };
            let x = encrypt_value(&o, "hello ünïcödé").unwrap();
            let y = encrypt_value(&o, "hello ünïcödé").unwrap();
            if m != "ECB" {
                assert_ne!(x, y, "{a} {m}: random IVs should differ");
            }
            assert_eq!(decrypt_value(&o, &x).unwrap(), "hello ünïcödé", "{a} {m}");
        }
    }
}

fn file(name: &str) -> String {
    let files: Value = serde_json::from_str(FILES).unwrap();
    files[name].as_str().unwrap_or_else(|| panic!("fixture {name}")).to_string()
}

/// YAML and .properties files with normal key/value lines: output identical to the jar's `file` mode.
#[test]
fn config_text_matches_jar_file_mode() {
    for (a, key) in [("AES", "MySecretKey12345"), ("DESede", "TripleDESKeyIs24Chars!!!"), ("Blowfish", "BlowfishKey-123456")] {
        for m in ["CBC", "ECB"] {
            let o = Options { algorithm: alg(a), mode: mode(m), key: key.into(), random_iv: false };
            let y = yaml(&o, &file("clean.yaml"), true).unwrap();
            // Intentional difference: for `'single quoted'` the jar encrypts the quote characters too,
            // so Mule would decrypt a wrong value. We encrypt the text inside the quotes.
            let single = format!("![{}]", encrypt_value(&o, "single quoted").unwrap());
            let jar_single = format!("![{}]", encrypt_value(&o, "'single quoted'").unwrap());
            assert_eq!(y.output, file(&format!("out.{a}.{m}.yaml")).replace(&jar_single, &single), "yaml {a} {m}");
            assert_eq!(yaml(&o, &y.output, false).unwrap().output.replace('\'', ""), file("clean.yaml").replace('\'', "").replace("spaced:    lots", "spaced: lots").replace("\"s3cret value\"   #", "\"s3cret value\" #"), "yaml round trip {a} {m}");
            let p = properties(&o, &file("clean.properties"), true).unwrap();
            assert_eq!(p.output, file(&format!("out.{a}.{m}.properties")), "properties {a} {m}");
        }
    }
}

/// "Whole text" is the jar's `file-level` mode: decrypting the jar's output gives the original text.
#[test]
fn whole_text_matches_jar_file_level() {
    let o = Options { algorithm: Algorithm::Aes, mode: Mode::Cbc, key: "MySecretKey12345".into(), random_iv: false };
    for (src, enc) in [("clean.yaml", "level.AES.CBC.yaml"), ("clean.properties", "level.AES.CBC.properties")] {
        assert_eq!(decrypt_value(&o, &file(enc)).unwrap(), file(src));
        assert_eq!(encrypt_value(&o, &file(src)).unwrap(), file(enc).trim());
    }
}

/// Lines the jar deletes or corrupts are kept instead.
#[test]
fn keeps_lines_the_jar_would_lose() {
    let o = Options { algorithm: Algorithm::Aes, mode: Mode::Cbc, key: "MySecretKey12345".into(), random_iv: false };
    let y = yaml(&o, "list:\n  - one\n  - two\nmulti: |\n  line one\n  line two\ndone: x\nalready: \"![abc]\"\n", true).unwrap();
    assert!(y.output.contains("  - one\n  - two\n"));
    assert!(y.output.contains("multi: |\n  line one\n  line two\n"));
    assert!(y.output.contains("already: \"![abc]\""));
    assert!(y.output.contains("done: ![") && y.changed == 1);
    let p = properties(&o, "! bang\ncolon.sep:colonvalue\nspace.sep spacevalue\nurl: http://x?a=b\nmulti=first \\\n  second\nalready=![abc]\n", true).unwrap();
    assert!(p.output.starts_with("! bang\ncolon.sep:!["), "{}", p.output);
    assert!(p.output.contains("space.sep !["));
    assert!(p.output.contains("already=![abc]"));
    let back = properties(&o, &p.output, false).unwrap().output;
    assert!(back.contains("colon.sep:colonvalue") && back.contains("space.sep spacevalue") && back.contains("url:http://x?a=b") && back.contains("multi=first second"), "{back}");
}

#[test]
fn rejects_bad_keys_like_the_jar() {
    let mk = |a, key: &str| Options { algorithm: a, mode: Mode::Cbc, key: key.into(), random_iv: false };
    assert!(encrypt_value(&mk(Algorithm::Aes, "short"), "x").is_err());
    assert!(encrypt_value(&mk(Algorithm::Des, "1234567"), "x").is_err());
    assert!(encrypt_value(&mk(Algorithm::DesEde, "1234567890123456"), "x").is_err());
    assert!(encrypt_value(&mk(Algorithm::Rc2, "abcd"), "x").is_err());
    assert!(decrypt_value(&mk(Algorithm::Aes, "WrongSecretKey12"), "c8sJ623qIhOo7ZvxH1dadQ==").is_err());
    assert_eq!(decrypt_value(&mk(Algorithm::Aes, "MySecretKey12345"), "![c8sJ623qIhOo7ZvxH1dadQ==]").unwrap(), "db-password");
}

/// Writes Rust random-IV encryptions to $SECURE_DUMP so the jar can decrypt them
/// (run: SECURE_DUMP=out.json cargo test dump_for_jar -- --ignored).
#[test]
#[ignore]
fn dump_for_jar() {
    let Ok(path) = std::env::var("SECURE_DUMP") else { return };
    let mut rows = vec![];
    for (a, key) in [("AES", "MySecretKey12345"), ("AES", "MySecretKey12345MySecretKey12345"), ("Blowfish", "abcd"), ("Blowfish", "BlowfishKey-123456"), ("DES", "DESkey12"), ("DESede", "TripleDESKeyIs24Chars!!!"), ("RC2", "abcde"), ("RC2", "RC2-Key-0123456789")] {
        for m in ["CBC", "CFB", "ECB", "OFB"] {
            for plain in ["", "db-password", "a longer value with spaces, symbols #:=! and ünïcödé €"] {
                let o = Options { algorithm: alg(a), mode: mode(m), key: key.into(), random_iv: true };
                rows.push(serde_json::json!({"alg": a, "mode": m, "key": key, "plain": plain, "cipher": encrypt_value(&o, plain).unwrap()}));
            }
        }
    }
    std::fs::write(path, serde_json::to_string_pretty(&rows).unwrap()).unwrap();
}
