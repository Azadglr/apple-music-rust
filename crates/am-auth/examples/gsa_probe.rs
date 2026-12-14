//! Probe the GrandSlam service from the Rust stack.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>o</key><string>init</string><key>u</key><string>provatest@example.com</string><key>ps</key><array><string>s2k</string><string>s2k_fo</string></array></dict></plist>"#;
    let response = reqwest::Client::builder().danger_accept_invalid_certs(true).build()?
        .post("https://gsa.apple.com/grandslam/GsService2")
        .header("Content-Type", "application/x-apple-plist")
        .header(
            "User-Agent",
            "AMPLibraryAgent/1.7 (Windows 10.0.26300 x64; x64) Chromium/158.0.4370.45 build/156 (dt:2)",
        )
        .body(body)
        .send()
        .await?;
    println!("status {}", response.status());
    let text = response.text().await?;
    println!("{}", &text[..text.len().min(400)]);
    Ok(())
}
