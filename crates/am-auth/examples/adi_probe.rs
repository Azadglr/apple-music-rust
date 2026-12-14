//! Prints the anisette headers for the stored device state at a fixed time.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "device.json".to_string());
    let seconds: u64 = std::env::args()
        .nth(2)
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_800_000_000);
    let text = std::fs::read_to_string(&path)?;
    let state = am_auth::adi::State::from_json(&text)?;
    println!("md   {}", am_auth::adi::otp_header(&state, seconds)?);
    println!("md-m {}", am_auth::adi::machine_header(&state));
    Ok(())
}
