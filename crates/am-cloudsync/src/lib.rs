//! Sincronizzazione della libreria con i server Apple Music (upload di brani
//! custom e aggiornamenti della libreria cloud).
//!
//! Implementa il flusso **Genius Fiber / UCGovernor** osservato nel client
//! Windows ufficiale (AMPLibraryAgent). Il riferimento tecnico consolidato è
//! `README.md`, sezione "Bag, SGCourier e upload della libreria":
//!
//! 1. bag versionato (`bag.xml?ix=6`) → URL dei servizi;
//! 2. sessione SAP/Mescal (capacità di firma opzionale, con degrado nativo);
//! 3. `requestCloudLibraryUpdate` → lo scheduler apre una sessione sul cloud;
//! 4. ciclo di download/upload del payload della libreria con retry.
//!
//! La firma della richiesta è il file di progetto `am-cloudsync`, mentre le
//! credenziali e la crittografia (anisette ADI, SAP) arrivano da `am-auth`.

pub mod account;
pub mod anisette;
pub mod bag;
pub mod daap;
pub mod error;
pub mod genius;
pub mod sap;
pub mod session;
pub mod sgcourier;
pub mod track_assets;
pub mod track_tags;
pub mod upload;
pub use session::refresh_saved_session;

pub use error::CloudSyncError;

/// Client HTTP per i servizi Apple: cookie jar (la sessione SAP ne dipende) e
/// catene TLS incomplete di `gsa.apple.com` accettate, come in `am-auth`.
pub fn http_client() -> Result<reqwest::Client, CloudSyncError> {
    let (client, _) = http_client_with_jar()?;
    Ok(client)
}

/// Client HTTP con accesso esplicito al cookie jar. Serve ai flussi che devono
/// initializzare la sessione salvata e poi propagare i cookie delle risposte.
pub fn http_client_with_jar(
) -> Result<(reqwest::Client, std::sync::Arc<reqwest::cookie::Jar>), CloudSyncError> {
    let jar = std::sync::Arc::new(reqwest::cookie::Jar::default());
    let client = reqwest::Client::builder()
        .cookie_provider(jar.clone())
        .danger_accept_invalid_certs(true)
        .build()
        .map_err(|e| CloudSyncError::Transport(format!("client HTTP: {e}")))?;
    Ok((client, jar))
}

#[cfg(test)]
mod tests {
    use super::http_client_with_jar;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn cookie_jar_keeps_saved_and_response_cookies() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("test server");
        let address = listener.local_addr().expect("server address");
        let server = tokio::spawn(async move {
            let mut requests = Vec::new();
            for set_cookie in [true, false] {
                let (mut socket, _) = listener.accept().await.expect("connection");
                let mut request = Vec::new();
                let mut buffer = [0u8; 4096];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = socket.read(&mut buffer).await.expect("request");
                    assert!(read > 0, "request ended before headers");
                    request.extend_from_slice(&buffer[..read]);
                }
                requests.push(String::from_utf8_lossy(&request).to_string());
                let set_cookie = if set_cookie {
                    "Set-Cookie: dcloc=response; Path=/\r\n"
                } else {
                    ""
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\n{set_cookie}Content-Length: 0\r\nConnection: close\r\n\r\n"
                );
                socket
                    .write_all(response.as_bytes())
                    .await
                    .expect("response");
            }
            requests
        });

        let (client, jar) = http_client_with_jar().expect("HTTP client");
        let url = reqwest::Url::parse(&format!("http://{address}/")).expect("test URL");
        jar.add_cookie_str("saved=present; Path=/", &url);

        client.get(url.clone()).send().await.expect("first request");
        client.get(url).send().await.expect("second request");

        let requests = server.await.expect("server task");
        assert!(requests[0]
            .to_ascii_lowercase()
            .contains("cookie: saved=present"));
        let second = requests[1].to_ascii_lowercase();
        assert!(
            second.contains("saved=present"),
            "saved cookie missing: {second}"
        );
        assert!(
            second.contains("dcloc=response"),
            "response cookie missing: {second}"
        );
    }
}
