//! Browser entry point for the Secure Properties website. Everything runs inside the page:
//! keys and values never leave the browser.

use wasm_bindgen::prelude::*;

/// Takes the same JSON request as the desktop app's `secure_properties` command
/// (`{algorithm, mode, key, randomIv, operation, format, input}`) and returns the outcome
/// as JSON (`{output, changed, failed, notes}`), or an error message.
#[wasm_bindgen(js_name = secureProperties)]
pub fn secure_properties(request_json: &str) -> Result<String, String> {
    let req: secure_props::Request = serde_json::from_str(request_json).map_err(|e| format!("Bad request: {e}"))?;
    let out = secure_props::run(&req)?;
    serde_json::to_string(&out).map_err(|e| e.to_string())
}
