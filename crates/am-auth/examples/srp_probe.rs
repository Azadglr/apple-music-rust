//! Prints the SRP proof for the fixed test vector.

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).expect("hex"))
        .collect()
}

fn main() {
    let salt = hex("00112233445566778899aabbccddeeff");
    let server = hex(concat!(
        "5b9e8f2f1c0d3b7a4e6f8a9b0c1d2e3f4a5b6c7d8e9f00112233445566778899",
        "aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff",
        "00112233445566778899aabbccddeeff00112233445566778899aabbccddeef001"
    ));
    let secret: Vec<u8> = (1u8..=32).collect();
    let client = am_auth::srp::Client::with_secret("ciao@gmail.com", "albero", &secret);
    let proof = client
        .proof(&salt, &server, 1000, "s2k_fo", None)
        .expect("proof");
    let encode = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    println!("public {}", encode(&client.public_minimal()));
    println!("m1 {}", encode(&proof.client_proof_bytes()));
    println!("m2 {}", encode(&proof.server_proof_bytes()));
}
