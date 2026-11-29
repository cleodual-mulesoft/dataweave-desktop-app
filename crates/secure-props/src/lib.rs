//! Mule Secure Configuration Properties: encrypt / decrypt values exactly like MuleSoft's
//! Secure Properties Tool (`secure-properties-tool.jar`), in pure Rust — no Java needed.
//!
//! Compatibility (taken from the tool's `mule-encryption` code and verified against its output):
//! - the key text's UTF-8 bytes are the key (no derivation);
//! - without a random IV, the IV is the first block of the key;
//! - with a random IV, a fresh IV is generated and stored in front of the ciphertext;
//! - ECB never uses an IV; all modes use PKCS5 padding (also CFB/OFB, full-block feedback);
//! - the result is standard Base64; in config files it is wrapped as `![...]`.

use base64::{engine::general_purpose::STANDARD as B64, Engine};
use cipher::{
    generic_array::GenericArray, AsyncStreamCipher, BlockCipher, BlockDecrypt, BlockDecryptMut, BlockEncrypt, BlockEncryptMut,
    crypto_common::InnerInit, InnerIvInit, KeyInit,
};

/// Blowfish with standard (big-endian) byte order, as in Java.
type Blowfish = blowfish::Blowfish;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Algorithm {
    #[serde(rename = "AES")]
    Aes,
    Blowfish,
    #[serde(rename = "DES")]
    Des,
    #[serde(rename = "DESede")]
    DesEde,
    #[serde(rename = "RC2")]
    Rc2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Mode {
    #[serde(rename = "CBC")]
    Cbc,
    #[serde(rename = "CFB")]
    Cfb,
    #[serde(rename = "ECB")]
    Ecb,
    #[serde(rename = "OFB")]
    Ofb,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Options {
    pub algorithm: Algorithm,
    pub mode: Mode,
    pub key: String,
    #[serde(default)]
    pub random_iv: bool,
}

fn pad(data: &[u8], bs: usize) -> Vec<u8> {
    let n = bs - data.len() % bs;
    let mut v = Vec::with_capacity(data.len() + n);
    v.extend_from_slice(data);
    v.extend(std::iter::repeat(n as u8).take(n));
    v
}

fn unpad(mut data: Vec<u8>, bs: usize) -> Result<Vec<u8>, String> {
    let bad = || "Wrong key or settings: the value could not be decrypted (bad padding).".to_string();
    let n = *data.last().ok_or_else(bad)? as usize;
    if n == 0 || n > bs || n > data.len() || !data[data.len() - n..].iter().all(|&b| b as usize == n) {
        return Err(bad());
    }
    data.truncate(data.len() - n);
    Ok(data)
}

fn random_bytes(n: usize) -> Result<Vec<u8>, String> {
    let mut v = vec![0u8; n];
    getrandom::getrandom(&mut v).map_err(|e| format!("No secure random source: {e}"))?;
    Ok(v)
}

/// Encrypts or decrypts `data` with an initialised block cipher, the jar's way.
fn process<C>(c: C, mode: Mode, key: &[u8], random_iv: bool, data: &[u8], encrypt: bool) -> Result<Vec<u8>, String>
where
    C: BlockCipher + BlockEncrypt + BlockDecrypt + Clone,
{
    let bs = C::block_size();
    if mode == Mode::Ecb {
        return if encrypt {
            Ok(ecb::Encryptor::<C>::inner_init(c).encrypt_padded_vec_mut::<cipher::block_padding::Pkcs7>(data))
        } else {
            if data.is_empty() || data.len() % bs != 0 {
                return Err("Not a valid encrypted value for this algorithm (wrong length).".into());
            }
            ecb::Decryptor::<C>::inner_init(c)
                .decrypt_padded_vec_mut::<cipher::block_padding::Pkcs7>(data)
                .map_err(|_| "Wrong key or settings: the value could not be decrypted (bad padding).".into())
        };
    }

    // IV: random (stored in front of the ciphertext) or the first block of the key,
    // zero-padded when the key is shorter than a block (Java's Arrays.copyOfRange)
    let key_iv = || {
        let mut v = key[..key.len().min(bs)].to_vec();
        v.resize(bs, 0);
        v
    };
    let (iv, body): (Vec<u8>, &[u8]) = if encrypt {
        (if random_iv { random_bytes(bs)? } else { key_iv() }, data)
    } else if random_iv {
        if data.len() < bs {
            return Err("Not a valid encrypted value: too short to contain a random IV.".into());
        }
        (data[..bs].to_vec(), &data[bs..])
    } else {
        (key_iv(), data)
    };
    if !encrypt && (body.is_empty() || body.len() % bs != 0) {
        return Err("Not a valid encrypted value for this algorithm (wrong length).".into());
    }
    let ivlen = |_| "Internal error: bad IV length".to_string();

    let out = match (mode, encrypt) {
        (Mode::Cbc, true) => cbc::Encryptor::<C>::inner_iv_slice_init(c, &iv)
            .map_err(ivlen)?
            .encrypt_padded_vec_mut::<cipher::block_padding::Pkcs7>(body),
        (Mode::Cbc, false) => cbc::Decryptor::<C>::inner_iv_slice_init(c, &iv)
            .map_err(ivlen)?
            .decrypt_padded_vec_mut::<cipher::block_padding::Pkcs7>(body)
            .map_err(|_| "Wrong key or settings: the value could not be decrypted (bad padding).".to_string())?,
        (Mode::Cfb, true) => {
            let mut buf = pad(body, bs);
            cfb_mode::Encryptor::<C>::inner_iv_slice_init(c, &iv).map_err(ivlen)?.encrypt(&mut buf);
            buf
        }
        (Mode::Cfb, false) => {
            let mut buf = body.to_vec();
            cfb_mode::Decryptor::<C>::inner_iv_slice_init(c, &iv).map_err(ivlen)?.decrypt(&mut buf);
            unpad(buf, bs)?
        }
        (Mode::Ofb, enc) => {
            // OFB: keystream = E(IV), E(E(IV)), ... XOR-ed with the data
            let mut buf = if enc { pad(body, bs) } else { body.to_vec() };
            let mut block = GenericArray::clone_from_slice(&iv);
            for chunk in buf.chunks_mut(bs) {
                c.encrypt_block(&mut block);
                chunk.iter_mut().zip(block.iter()).for_each(|(b, k)| *b ^= k);
            }
            if enc {
                buf
            } else {
                unpad(buf, bs)?
            }
        }
        (Mode::Ecb, _) => unreachable!(),
    };

    if encrypt && random_iv {
        let mut v = iv;
        v.extend_from_slice(&out);
        Ok(v)
    } else {
        Ok(out)
    }
}

/// Key-length rules, matching the jar's error cases.
fn check_key(alg: Algorithm, key: &[u8]) -> Result<(), String> {
    let ok = match alg {
        Algorithm::Aes => matches!(key.len(), 16 | 24 | 32),
        Algorithm::Des => key.len() == 8,
        Algorithm::DesEde => key.len() == 24,
        Algorithm::Rc2 => (5..=128).contains(&key.len()),
        Algorithm::Blowfish => (4..=56).contains(&key.len()),
    };
    if ok {
        return Ok(());
    }
    Err(match alg {
        Algorithm::Aes => format!("AES needs a 16, 24 or 32 character key (this one is {}).", key.len()),
        Algorithm::Des => format!("DES needs an 8 character key (this one is {}).", key.len()),
        Algorithm::DesEde => format!("DESede (Triple DES) needs a 24 character key (this one is {}).", key.len()),
        Algorithm::Rc2 => format!("RC2 needs a key of 5 to 128 characters (this one is {}).", key.len()),
        Algorithm::Blowfish => format!("Blowfish needs a key of 4 to 56 characters (this one is {}).", key.len()),
    })
}

fn crypt(o: &Options, data: &[u8], encrypt: bool) -> Result<Vec<u8>, String> {
    let key = o.key.as_bytes();
    check_key(o.algorithm, key)?;
    let bad = |_| "Invalid key".to_string();
    match o.algorithm {
        Algorithm::Aes => match key.len() {
            16 => process(aes::Aes128::new_from_slice(key).map_err(bad)?, o.mode, key, o.random_iv, data, encrypt),
            24 => process(aes::Aes192::new_from_slice(key).map_err(bad)?, o.mode, key, o.random_iv, data, encrypt),
            _ => process(aes::Aes256::new_from_slice(key).map_err(bad)?, o.mode, key, o.random_iv, data, encrypt),
        },
        Algorithm::Blowfish => process(Blowfish::new_from_slice(key).map_err(bad)?, o.mode, key, o.random_iv, data, encrypt),
        Algorithm::Des => process(des::Des::new_from_slice(key).map_err(bad)?, o.mode, key, o.random_iv, data, encrypt),
        Algorithm::DesEde => process(des::TdesEde3::new_from_slice(key).map_err(bad)?, o.mode, key, o.random_iv, data, encrypt),
        // Java's RC2 uses the key length as its effective key bits
        Algorithm::Rc2 => process(rc2::Rc2::new_with_eff_key_len(key, key.len() * 8), o.mode, key, o.random_iv, data, encrypt),
    }
}

/// Encrypts one value to Base64 (no `![...]` wrapper), like the jar's `string encrypt`.
pub fn encrypt_value(o: &Options, plain: &str) -> Result<String, String> {
    Ok(B64.encode(crypt(o, plain.as_bytes(), true)?))
}

/// Decrypts one Base64 value. A `![...]` wrapper and surrounding whitespace are accepted too.
pub fn decrypt_value(o: &Options, encrypted: &str) -> Result<String, String> {
    let t = encrypted.trim();
    let t = t.strip_prefix("![").and_then(|s| s.strip_suffix(']')).unwrap_or(t).trim();
    let bytes = B64.decode(t).map_err(|_| "Not a valid encrypted value (it is not Base64).".to_string())?;
    let plain = crypt(o, &bytes, false)?;
    String::from_utf8(plain).map_err(|_| "Wrong key or settings: the decrypted bytes are not text.".to_string())
}

// ---------------------------------------------------------------- config text (YAML / .properties)

/// What happened to each line, shown to the user.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub output: String,
    pub changed: usize,
    /// values that could not be decrypted (left unchanged)
    pub failed: usize,
    pub notes: Vec<String>,
}

impl Outcome {
    /// Nothing decrypted but something failed: almost certainly a wrong key or wrong settings.
    fn check(self) -> Result<Self, String> {
        if self.changed == 0 && self.failed > 0 {
            return Err(self.notes.first().cloned().unwrap_or_else(|| "Nothing could be decrypted.".into()));
        }
        Ok(self)
    }
}

fn split_inline_comment(s: &str) -> (&str, &str) {
    // a YAML comment starts at " #" outside quotes
    let (mut in_s, mut in_d) = (false, false);
    let b = s.as_bytes();
    for i in 0..b.len() {
        match b[i] {
            b'\'' if !in_d => in_s = !in_s,
            b'"' if !in_s => in_d = !in_d,
            b'#' if !in_s && !in_d && i > 0 && (b[i - 1] == b' ' || b[i - 1] == b'\t') => return (&s[..i], &s[i..]),
            _ => {}
        }
    }
    (s, "")
}

/// Per-value YAML transform. Normal `key: value` lines produce exactly the jar's output; lines the
/// jar would delete or corrupt (lists, block scalars, flow collections, already-encrypted values)
/// are left as they are and reported.
pub fn yaml(o: &Options, text: &str, encrypt: bool) -> Result<Outcome, String> {
    let mut out = Outcome::default();
    let mut lines = Vec::new();
    let mut block_indent: Option<usize> = None; // inside a `|` / `>` block scalar
    for (n, line) in text.split('\n').enumerate() {
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if let Some(bi) = block_indent {
            if trimmed.is_empty() || indent > bi {
                lines.push(line.to_string());
                continue;
            }
            block_indent = None;
        }
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "---" || trimmed == "..." {
            lines.push(line.to_string());
            continue;
        }
        if trimmed.starts_with("- ") || trimmed == "-" {
            if encrypt {
                out.notes.push(format!("Line {}: list item left unchanged (Mule secure properties don't support lists).", n + 1));
            }
            lines.push(line.to_string());
            continue;
        }
        // key: value
        let Some(colon) = find_yaml_colon(trimmed) else {
            lines.push(line.to_string());
            continue;
        };
        let key_part = &trimmed[..colon];
        let rest = trimmed[colon + 1..].trim_start();
        let (value_raw, comment) = split_inline_comment(rest);
        let value_raw = value_raw.trim_end();
        if value_raw.is_empty() {
            lines.push(line.to_string()); // parent of a nested map
            continue;
        }
        if value_raw.starts_with('|') || value_raw.starts_with('>') {
            block_indent = Some(indent);
            out.notes.push(format!("Line {}: multi-line block left unchanged; put the value on one line to {}.", n + 1, if encrypt { "encrypt" } else { "decrypt" }));
            lines.push(line.to_string());
            continue;
        }
        if value_raw.starts_with('[') || value_raw.starts_with('{') || value_raw.starts_with('&') || value_raw.starts_with('*') {
            out.notes.push(format!("Line {}: lists, maps and anchors are left unchanged.", n + 1));
            lines.push(line.to_string());
            continue;
        }
        let (quote, inner) = if value_raw.len() >= 2 && value_raw.starts_with('"') && value_raw.ends_with('"') {
            ("\"", &value_raw[1..value_raw.len() - 1])
        } else if value_raw.len() >= 2 && value_raw.starts_with('\'') && value_raw.ends_with('\'') {
            ("'", &value_raw[1..value_raw.len() - 1])
        } else {
            ("", value_raw)
        };
        let is_enc = inner.starts_with("![") && inner.ends_with(']');
        let new_value = if encrypt {
            if is_enc {
                out.notes.push(format!("Line {}: already encrypted, left unchanged.", n + 1));
                lines.push(line.to_string());
                continue;
            }
            let enc = format!("![{}]", encrypt_value(o, inner)?);
            // the jar keeps double quotes and drops single quotes
            if quote == "\"" { format!("\"{enc}\"") } else { enc }
        } else {
            if !is_enc {
                lines.push(line.to_string());
                continue;
            }
            match decrypt_value(o, inner) {
                Ok(plain) => format!("{quote}{plain}{quote}"),
                Err(e) => {
                    out.failed += 1;
                    out.notes.push(format!("Line {}: not decrypted, left unchanged ({e})", n + 1));
                    lines.push(line.to_string());
                    continue;
                }
            }
        };
        out.changed += 1;
        let comment = if comment.is_empty() { String::new() } else { format!(" {comment}") };
        lines.push(format!("{}{}: {}{}", &line[..indent], key_part, new_value, comment));
    }
    out.output = lines.join("\n");
    out.check()
}

/// The `:` that separates a YAML key from its value (outside quotes, followed by space or end).
fn find_yaml_colon(s: &str) -> Option<usize> {
    let (mut in_s, mut in_d) = (false, false);
    let b = s.as_bytes();
    for i in 0..b.len() {
        match b[i] {
            b'\'' if !in_d => in_s = !in_s,
            b'"' if !in_s => in_d = !in_d,
            b':' if !in_s && !in_d && (i + 1 == b.len() || b[i + 1] == b' ' || b[i + 1] == b'\t') => return Some(i),
            _ => {}
        }
    }
    None
}

/// Per-value `.properties` transform. `key=value` lines produce exactly the jar's output; `:` and
/// whitespace separators, `!` comments and `\` continuation lines are handled correctly instead of
/// being deleted as the jar does.
pub fn properties(o: &Options, text: &str, encrypt: bool) -> Result<Outcome, String> {
    let mut out = Outcome::default();
    let mut lines = Vec::new();
    let raw: Vec<&str> = text.split('\n').collect();
    let mut i = 0;
    while i < raw.len() {
        let line = raw[i];
        let start_line = i + 1;
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('!') {
            lines.push(line.to_string());
            i += 1;
            continue;
        }
        // join `\` continuation lines into one logical line
        let mut logical = line.trim_end_matches('\r').to_string();
        let mut joined = 0;
        while ends_with_unescaped_backslash(&logical) && i + 1 < raw.len() {
            logical.pop();
            i += 1;
            joined += 1;
            logical.push_str(raw[i].trim_start());
        }
        i += 1;
        // separator: first unescaped `=`, `:` or whitespace
        let indent = logical.len() - logical.trim_start().len();
        let body = &logical[indent..];
        let (sep_at, sep_len) = match find_properties_separator(body) {
            Some(x) => x,
            None => {
                lines.push(logical.clone());
                continue;
            }
        };
        let key_and_sep = &logical[..indent + sep_at + sep_len];
        let value = logical[indent + sep_at + sep_len..].trim();
        if value.is_empty() {
            lines.push(logical.clone());
            continue;
        }
        let is_enc = value.starts_with("![") && value.ends_with(']');
        let new_value = if encrypt {
            if is_enc {
                out.notes.push(format!("Line {start_line}: already encrypted, left unchanged."));
                lines.push(logical.clone());
                continue;
            }
            format!("![{}]", encrypt_value(o, value)?)
        } else {
            if !is_enc {
                lines.push(logical.clone());
                continue;
            }
            match decrypt_value(o, value) {
                Ok(plain) => plain,
                Err(e) => {
                    out.failed += 1;
                    out.notes.push(format!("Line {start_line}: not decrypted, left unchanged ({e})"));
                    lines.push(logical.clone());
                    continue;
                }
            }
        };
        if joined > 0 {
            out.notes.push(format!("Line {start_line}: value continued over {} lines was joined into one.", joined + 1));
        }
        out.changed += 1;
        lines.push(format!("{key_and_sep}{new_value}"));
    }
    out.output = lines.join("\n");
    out.check()
}

fn ends_with_unescaped_backslash(s: &str) -> bool {
    s.chars().rev().take_while(|&c| c == '\\').count() % 2 == 1
}

/// Returns (index, length) of the key/value separator including surrounding whitespace before
/// `=`/`:` (the jar keeps the key part exactly as written, then writes the value right after).
fn find_properties_separator(body: &str) -> Option<(usize, usize)> {
    let b = body.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'=' | b':' => return Some((i, 1)),
            b' ' | b'\t' | b'\x0c' => {
                // whitespace ends the key; an `=`/`:` after it is still the separator
                let mut j = i;
                while j < b.len() && matches!(b[j], b' ' | b'\t' | b'\x0c') {
                    j += 1;
                }
                if j < b.len() && (b[j] == b'=' || b[j] == b':') {
                    return Some((j, 1));
                }
                return Some((i, j - i));
            }
            _ => i += 1,
        }
    }
    None
}

// ---------------------------------------------------------------- one request (desktop and web)

/// One Encrypt / Decrypt request from the UI.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    #[serde(flatten)]
    pub options: Options,
    /// "encrypt" | "decrypt"
    pub operation: String,
    /// "value" | "yaml" | "properties" | "text"
    pub format: String,
    pub input: String,
}

/// Encrypts or decrypts pasted text the way MuleSoft's Secure Properties Tool does.
pub fn run(req: &Request) -> Result<Outcome, String> {
    let encrypt = match req.operation.as_str() {
        "encrypt" => true,
        "decrypt" => false,
        other => return Err(format!("Unknown operation \"{other}\"")),
    };
    let o = &req.options;
    let single = |text: String| Outcome { output: text, changed: 1, ..Default::default() };
    match req.format.as_str() {
        "value" => {
            let input = req.input.trim_end_matches(['\r', '\n']);
            if encrypt {
                encrypt_value(o, input).map(|v| single(format!("![{v}]")))
            } else {
                decrypt_value(o, input).map(single)
            }
        }
        "text" => if encrypt { encrypt_value(o, &req.input) } else { decrypt_value(o, &req.input) }.map(single),
        "yaml" => yaml(o, &req.input, encrypt),
        "properties" => properties(o, &req.input, encrypt),
        other => Err(format!("Unknown format \"{other}\"")),
    }
}

#[cfg(test)]
mod tests;
