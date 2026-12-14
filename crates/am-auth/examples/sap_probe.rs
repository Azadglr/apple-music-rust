//! Diagnostic for the SAP handshake stages.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let http = reqwest::Client::new();
    let cert_url = "https://s.mzstatic.com/sap/setupCert.plist";
    let body = http.get(cert_url).send().await?.text().await?;
    println!("cert plist {} byte", body.len());
    println!("tronco: {}", &body[..body.len().min(120)]);
    Ok(())
}
