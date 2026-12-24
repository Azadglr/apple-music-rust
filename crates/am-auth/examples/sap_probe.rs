//! Probe: apre una sessione SAP e stampa struttura del blob + firma di prova.

use am_auth::sap::{self, Platform};

fn http_client() -> anyhow::Result<reqwest::Client> {
    let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
    Ok(reqwest::Client::builder()
        .cookie_provider(jar)
        .danger_accept_invalid_certs(true)
        .build()?)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let http = http_client()?;
    let headers: Vec<(String, String)> = vec![];
    let session = sap::open_platform(
        &http,
        "https://s.mzstatic.com/sap/setupCert.plist",
        "https://fpinit.itunes.apple.com/v1/signSapSetup",
        Platform::Windows,
        &headers,
    )
    .await?;
    let body = b"<probe>hello</probe>";
    let sig = session.sign(body)?;
    println!("firma: {} byte", sig.len());
    println!(
        "head: {}",
        sig[..40]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    let blen = u32::from_be_bytes([sig[33], sig[34], sig[35], sig[36]]) as usize;
    println!("blob_len nel pacchetto: {blen}, resto: {}", sig.len() - 37);
    println!(
        "blob head: {}",
        sig[37..57]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    println!(
        "tail pacchetto: {}",
        sig[sig.len().saturating_sub(16)..]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    Ok(())
}
