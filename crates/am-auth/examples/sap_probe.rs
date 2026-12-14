//! Captures a SAP setup reply so both implementations can decode the same bytes.

use am_auth::sap;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if std::env::args().any(|a| a == "decode-only") {
        let reply = std::fs::read("D:/DeepSeek/tools/reply.bin")?;
        let entropy_vec = std::fs::read("D:/DeepSeek/tools/entropy.bin")?;
        let mut entropy = [0u8; 104];
        entropy.copy_from_slice(&entropy_vec);
        match sap::decode_reply(&reply, &entropy) {
            Ok((mac, key)) => {
                println!("mac {}", hex(&mac));
                println!("key {}", hex(&key));
            }
            Err(error) => println!("errore decodifica: {error}"),
        }
        return Ok(());
    }
    let http = reqwest::Client::new();
    let body = http
        .get("https://s.mzstatic.com/sap/setupCert.plist")
        .send()
        .await?
        .text()
        .await?;
    let start = body.find("<data>").expect("data") + 6;
    let end = body[start..].find("</data>").expect("end") + start;
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    let container = engine.decode(body[start..end].trim().replace(char::is_whitespace, ""))?;
    let (modulus, identifier) = sap::certificate_parameters(&container)?;
    let mut entropy = [0u8; 104];
    for (index, slot) in entropy.iter_mut().enumerate() {
        *slot = index as u8;
    }
    let packet = sap::request_packet(&modulus, &identifier, &entropy)?;
    let request = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
<key>sign-sap-setup-buffer</key><data>{}</data></dict></plist>",
        engine.encode(&packet)
    );
    let response = http
        .post("https://fpinit.itunes.apple.com/v1/signSapSetup/legacy")
        .header("Content-Type", "application/x-plist")
        .header("X-Apple-Client-Application", "com.apple.AMPLibraryAgent")
        .body(request)
        .send()
        .await?;
    println!("setup {}", response.status());
    let text = response.text().await?;
    let start = text.find("<data>").expect("reply data") + 6;
    let end = text[start..].find("</data>").expect("reply end") + start;
    let reply = engine.decode(text[start..end].trim().replace(char::is_whitespace, ""))?;
    std::fs::write("D:/DeepSeek/tools/reply.bin", &reply)?;
    std::fs::write("D:/DeepSeek/tools/entropy.bin", entropy)?;
    std::fs::write("D:/DeepSeek/tools/cert.bin", &container)?;
    println!("reply {} byte", reply.len());
    let entropy: [u8; 104] = pathlib_entropy(&entropy);
    println!(
        "staged {}",
        sap::debug_staged(&reply)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    if let Ok(material) = sap::debug_material(&reply, &entropy) {
        std::fs::write("D:/DeepSeek/tools/material_rs.bin", &material).ok();
    }
    {
        let key = &entropy[56..72];
        let cipher = hex_bytes("8743b6528d143f85400caeeb345fcb9c");
        println!("rs plain {}", hex(&sap::debug_decrypt(key, &cipher)));
    }
    match sap::decode_reply(&reply, &entropy) {
        Ok((mac, key)) => {
            println!("mac {}", hex(&mac));
            println!("key {}", hex(&key));
        }
        Err(error) => println!("errore decodifica: {error}"),
    }
    Ok(())
}

fn pathlib_entropy(bytes: &[u8]) -> [u8; 104] {
    let mut out = [0u8; 104];
    out.copy_from_slice(bytes);
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_bytes(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}
