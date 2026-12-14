//! Embeds the Google OAuth client (Desktop app type) of your own GCP project
//! from `secrets/google_oauth_client.json` (gitignored). Without it the app
//! builds, but Google sign-in is unavailable.

fn main() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../secrets/google_oauth_client.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let field = |name: &str| -> Option<String> {
        let start = text.find(&format!("\"{name}\""))?;
        let rest = &text[start..];
        let value = rest.split(':').nth(1)?.trim_start();
        let value = value.strip_prefix('"')?;
        Some(value[..value.find('"')?].to_string())
    };
    if let (Some(id), Some(secret)) = (field("client_id"), field("client_secret")) {
        println!("cargo:rustc-env=MB_GOOGLE_CLIENT_ID={id}");
        println!("cargo:rustc-env=MB_GOOGLE_CLIENT_SECRET={secret}");
    }
}
