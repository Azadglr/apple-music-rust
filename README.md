# apple-music-rust

Client desktop nativo per Apple Music, scritto in Rust, per Windows e Linux.
Lossless e Hi-Res Lossless fino a 24-bit/192 kHz, uscita bit-perfect quando il percorso
audio lo consente, automix con analisi BPM/tonalità, interfaccia Iced.

> Stato: **alpha funzionante**. Brano intero, lossless e Hi-Res, con uscita bit-perfect:
> verificato su 24-bit/48 kHz e 24-bit/192 kHz. Il motore predefinito è **Hiro** (Python,
> nessun privilegio) perché le chiavi FairPlay sono per traccia; il motore nativo resta
> disponibile, con copertura limitata al primo frammento se non c'è un servizio di chiavi.
> Vedi [docs/WRAPPER.md](docs/WRAPPER.md).

## Perché esiste

Apple non offre un SDK desktop per Windows o Linux. Il web player è limitato a AAC
256 kbps e un'app basata su browser non può controllare formato, buffer, modalità
esclusiva o DSP. Questo progetto prende l'altra strada: legge il manifest Apple, scarica
le rese Lossless, **decifra FairPlay in locale** e decodifica ALAC a valle, così il
formato, il dispositivo e il percorso restano sotto il nostro controllo.

I dettagli, le fonti e i limiti sono in [docs/FEASIBILITY.md](docs/FEASIBILITY.md).

## Cosa fa

- **Apple Music**: accesso con developer token + `media-user-token`, ricerca, album,
  artisti, playlist, libreria, preferiti, testi sincronizzati.
- **Servizio di chiavi**: `wrapper` via HTTP (`/` o `/key`), con contesto preshare di
  riserva e avviso esplicito quando non basta.
- **Qualità misurata**: ogni brano riporta la resa reale letta dal manifest
  (`alac` 16/24-bit, 44.1–192 kHz, Atmos, AAC). Nessun badge inventato.
- **Motore audio indipendente**: thread di decodifica, ring buffer lock-free, callback
  di output senza allocazioni.
- **Bit-Perfect Mode**: nessun DSP, nessun volume digitale, nessun resampling quando la
  sorgente e il dispositivo coincidono e la modalità è esclusiva.
- **Backend**: WASAPI esclusivo su Windows, ALSA `hw:` su Linux, condiviso via CPAL.
- **Diagnostica**: codec, bit depth, sample rate, canali, dispositivo, formato di uscita,
  limitazioni del percorso, verdetto bit-perfect.
- **Automix**: BPM, tonalità (Camelot), energia, struttura; profili Smooth, DJ,
  Harmonic, Energetic, Intelligent; time-stretch WSOLA.
- **Libreria locale**: scansione, tag, artwork, ricerca, preferiti, cronologia.

## Cosa non fa (ancora)

- Nessuna gestione dell'installazione del servizio `wrapper` (va avviato a parte).
- Nessun download offline persistente dei brani Apple.
- Nessun backend di media-session di sistema (MPRIS/SMTC) — è previsto.
- Atmos viene mostrato e seleso, non decodificato in multicanale.
- L'accesso di sistema ai file (`rfd`) non è collegato: l'import cartella si pilotta
  dalla configurazione.

## Requisiti

- Rust stabile ≥ 1.82.
- Windows 10/11 con MSVC, oppure Linux con `libasound2-dev` e `pkg-config`.
- Account Apple Music con abbonamento attivo.
- Un servizio di chiavi compatibile con l'API `wrapper` (`GET /key`), raggiungibile in
  locale o in rete. Senza, l'app usa il contesto preshare incorporato.

## Compilare

```bash
cargo build --release -p am-app
```

Eseguire:

```bash
./target/release/apple-music-rust
```

Su Windows, dal repository:

```bat
avvia.cmd
```

oppure direttamente `target\release\apple-music-rust.exe`. Se `cargo` non viene
riconosciuto, la sua directory (`%USERPROFILE%\.cargo\bin`) non è nel PATH: apri un
terminale nuovo dopo averla aggiunta, oppure usa il percorso completo del binario. Il
launcher `avvia.cmd` non richiede cargo.

Configurazione: `%APPDATA%\apple-music-rust\AppleMusicRust\config.toml`
(Windows) o `~/.config/apple-music-rust/config.toml` (Linux).

## Accedere all'account

Serve un abbonamento attivo e un servizio di chiavi (`wrapper`) raggiungibile. Il
cookie `media-user-token` si ottiene dal browser già autenticato su `music.apple.com`.

Da terminale:

```bash
# da un export Netscape
apple-music-rust --login --cookie-file cookies.txt
# oppure incollando il solo valore
apple-music-rust --login

apple-music-rust --whoami            # verifica la sessione
apple-music-rust --probe <id-brano>  # prova il percorso lossless e misura il PCM
```

Da interfaccia: **Account** nella barra laterale, incolla il cookie, imposta l'URL del
wrapper, premi Connetti.

La sessione è salvata in `session.json` nella directory dati con permessi del solo
proprietario. Il developer token viene ricavato dal bundle web e rinnovato prima della
scadenza. `--probe` scarica un secondo di audio, lo decifra, lo decodifica e riporta
formato misurato, RMS e picco: è la verifica end-to-end del percorso.

## Struttura

```
crates/
  am-core        tipi di dominio, descrittori di formato, tier di qualità
  am-config      configurazione tipizzata, percorsi
  am-db          SQLite (libreria, cronologia, preferiti, cache analisi)
  am-fairplay    decifratura FairPlay SAMPLE-AES (Temari vendorizzato, MIT)
  am-output      enumerazione dispositivi, WASAPI esclusivo, ALSA hw, condiviso CPAL
  am-audio       motore: deck, ring buffer, trasporto, diagnostica, bit-perfect
  am-analysis    DSP offline: BPM, tonalità, energia, loudness, struttura
  am-automix     pianificazione transizioni, WSOLA
  am-applemusic  token, client API, manifest, chiavi, fetch+decifratura, testi
  am-catalog     facciata neutra su Apple e libreria locale
  am-local       scansione e import
  am-meta        tag e artwork
  am-platform    informazioni di piattaforma, media control
  am-ui          interfaccia Iced
  am-tests       test di integrazione fra crate (scansione → catalogo → motore)
  am-app         binario
```

Le regole di dipendenza sono in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Test

```bash
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
```

## Licenza

MIT OR Apache-2.0. Il crate `am-fairplay` è una copia vendorizzata di
[Temari](https://github.com/WorldObservationLog/Temari) (MIT); il testo della licenza
originale è in `crates/am-fairplay/LICENSE-temari`.

Apple Music è un marchio di Apple Inc. Questo progetto non è affiliato ad Apple.
