# apple-music-rust

Client desktop nativo per Apple Music, scritto in Rust, per Windows e Linux.
Lossless e Hi-Res Lossless fino a 24-bit/192 kHz, uscita bit-perfect quando il percorso
audio lo consente, automix con analisi BPM/tonalità, interfaccia Iced.

> Stato: **alpha funzionante**. Brano intero in streaming a frammenti, lossless e Hi-Res,
> con uscita bit-perfect verificata su 24-bit/48 kHz e 24-bit/192 kHz. FairPlay è gestito
> interamente in Rust: il client costruisce l'SPC v2, richiede il CKC al servizio FPS di
> Apple, lo scarta con la chiave di sessione e decifra i campioni `cbcs`; non serve
> Python, né un servizio di chiavi esterno.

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
- **FairPlay nativo**: SPC v2 e CKC gestiti in Rust, firma SAP della sessione Store,
  chiavi per traccia richieste al servizio FPS di Apple e decifratura `cbcs`
  (AES-128-CBC con sottocampioni) campione per campione.
- **Streaming**: i frammenti HLS vengono scaricati, decifrati e passati al decoder uno
  alla volta con un canale limitato; il brano parte dopo il primo frammento e la RAM
  resta costante. Il seek riapre il flusso dal segmento che contiene il punto richiesto.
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

- Il provisioning ADI di un nuovo dispositivo non è ancora incluso: l'app usa uno stato
  già provisionato (`auth_device.json`, `store_device.json`, `identity.json`) nella
  cartella dati. Login e riproduzione non dipendono più da Python.
- L'accesso con il solo cookie `media-user-token` consente il catalogo ma non la
  riproduzione: il servizio FPS richiede la sessione Store ottenuta con email e password.
- Nessun download offline persistente dei brani Apple.
- Nessun backend di media-session di sistema (MPRIS/SMTC) — è previsto.
- Atmos viene mostrato e seleso, non decodificato in multicanale.
- L'accesso di sistema ai file (`rfd`) non è collegato: l'import cartella si pilotta
  dalla configurazione.

## Requisiti

- Rust stabile ≥ 1.82.
- Windows 10/11 con MSVC, oppure Linux con `libasound2-dev` e `pkg-config`.
- Account Apple Music con abbonamento attivo.
- Uno stato dispositivo ADI già provisionato nella cartella dati (vedi sopra).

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

### Build di test per un altro PC

Per provare l'app su un altro computer senza copiare a mano lo stato dispositivo,
esiste una build privata che incorpora i due profili ADI provisionati. I file vanno
messi in `seed/` (escluso da git) e la build si fa con
`cargo build -p am-app --release --features bundled-device-state`: al primo avvio
l'exe li scrive nella cartella dati solo se mancano entrambi. Non contiene sessione,
token o password di account. **Non distribuire** un exe così: contiene l'identità
dispositivo; per la distribuzione serve il provisioning ADI nativo, ancora mancante.

## Accedere all'account

Serve un abbonamento attivo e uno stato dispositivo ADI provisionato. L'accesso
consigliato usa email e password Apple ID (SRP, con codice a due fattori se richiesto).

Da terminale:

```bash
# da un export Netscape
apple-music-rust --login --cookie-file cookies.txt
# oppure incollando il solo valore
apple-music-rust --login

apple-music-rust --login-password --email nome@esempio.com
apple-music-rust --whoami            # verifica la sessione
apple-music-rust --probe <id-brano>  # prova il percorso lossless e misura il PCM
```

Da interfaccia: **Account** nella barra laterale, inserisci email e password (e il codice
a due fattori se richiesto), premi **Accedi**.

La sessione è salvata in `session.json` nella directory dati con permessi del solo
proprietario, insieme alla sessione Store necessaria per FairPlay. Il developer token
viene ricavato dal bundle web e rinnovato prima della scadenza. `--probe` scarica una
porzione di audio, la decifra, la decodifica e riporta formato misurato, RMS e picco: è
la verifica end-to-end del percorso.

## Struttura

```
crates/
  am-core        tipi di dominio, descrittori di formato, tier di qualità
  am-config      configurazione tipizzata, percorsi
  am-db          SQLite (libreria, cronologia, preferiti, cache analisi)
  am-fps         FairPlay Streaming: SPC v2, CKC e `cbcs` (porta di kotone, MIT)
  am-output      enumerazione dispositivi, WASAPI esclusivo, ALSA hw, condiviso CPAL
  am-audio       motore: deck, ring buffer, trasporto, diagnostica, bit-perfect
  am-analysis    DSP offline: BPM, tonalità, energia, loudness, struttura
  am-automix     pianificazione transizioni, WSOLA
  am-applemusic  token, client API, manifest, chiavi FPS, streaming+decifratura, testi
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

MIT OR Apache-2.0. Il crate `am-fps` è un port in Rust di parti di
[kotone](https://pypi.org/project/kotone/) (MIT, WorldObservationLog); il testo della
licenza originale è in `crates/am-fps/LICENSE-kotone`.

Apple Music è un marchio di Apple Inc. Questo progetto non è affiliato ad Apple.
