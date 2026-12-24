//! Firma un file con la sessione SAP e stampa X-Apple-ActionSignature base64.
//! Uso: sap_sign_file <file_body> [tail_esadecimale]

use am_auth::sap::{self, Platform};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args
        .first()
        .ok_or_else(|| anyhow::anyhow!("uso: sap_sign_file <file> [tail_hex]"))?;
    let body = std::fs::read(path)?;
    let http = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()?;
    let session = sap::open_platform(
        &http,
        "https://s.mzstatic.com/sap/setupCert.plist",
        "https://fpinit.itunes.apple.com/v1/signSapSetup",
        Platform::Windows,
        &[],
    )
    .await?;
    let mut sig = session.sign(&body)?;
    // Tail di default: quello observationalato sul client reale di oggi (6 byte).
    let tail_hex = args.get(1).map(|s| s.as_str()).unwrap_or("010404020100");
    let tail = (0..tail_hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&tail_hex[i..i + 2], 16))
        .collect::<Result<Vec<u8>, _>>()?;
    sig.extend_from_slice(&tail);
    use base64::Engine as _;
    println!("{}", base64::engine::general_purpose::STANDARD.encode(&sig));
    Ok(())
}
