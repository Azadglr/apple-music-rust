# apple-music-rust

Client desktop nativo per Apple Music, scritto in Rust, per Windows e Linux.
Lossless e Hi-Res Lossless fino a 24-bit/192 kHz, uscita bit-perfect quando il percorso
audio lo consente, automix con analisi BPM/tonalità e interfaccia desktop `rust-glass`.

> Stato: **alpha funzionante**. Brano intero in streaming a frammenti, lossless e Hi-Res,
> con uscita bit-perfect verificata su 24-bit/48 kHz e 24-bit/192 kHz. FairPlay è gestito
> interamente in Rust: il client costruisce l'SPC v2, richiede il CKC al servizio FPS di
> Apple, lo scarta con la chiave di sessione e decifra i campioni `cbcs`; non serve
> Python, né un servizio di chiavi esterno. Anche il provisioning ADI del dispositivo
> avviene in Rust al primo accesso, senza file dispositivo preconfezionati: il
> percorso è stato verificato da cartella dati vuota con un account reale.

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
- **Dispositivo automatico**: al primo accesso il client crea da sé i profili ADI
  Windows e Store, con entropia hardware, selector e nonce nuovi; nessun seed e nessun
  passaggio Python.
- **FairPlay nativo**: SPC v2 e CKC gestiti in Rust, firma SAP della sessione Store,
  chiavi per traccia richieste al servizio FPS di Apple e decifratura `cbcs`
  (AES-128-CBC con sottocampioni) campione per campione.
- **Streaming**: i frammenti HLS vengono scaricati, decifrati e passati al decoder uno
  alla volta con un canale limitato; il brano parte dopo il primo frammento e la RAM
  resta costante. Il seek riapre il flusso dal segmento che contiene il punto richiesto.
- **Modalità connessione lenta**: opzionale e **spenta di default** (Impostazioni →
  Connessione → Modalità connessione lenta). Tiene in RAM i segmenti già scaricati e
  decifrati del brano corrente, così tornando indietro non vengono riscaricati; si
  attiva a caldo e vale dai segmenti successivi. Usa più memoria, soprattutto su
  Hi-Res.
- **Qualità misurata**: ogni brano riporta la resa reale letta dal manifest
  (`alac` 16/24-bit, 44.1–192 kHz, Atmos, AAC). Nessun badge inventato.
- **Motore audio indipendente**: thread di decodifica, ring buffer lock-free, callback
  di output senza allocazioni; il seek è sfumato in ingresso e in uscita per evitare
  click sul taglio.
- **Bit-Perfect Mode**: nessun DSP, nessun volume digitale, nessun resampling quando la
  sorgente e il dispositivo coincidono e la modalità è esclusiva.
- **Backend**: WASAPI esclusivo su Windows, ALSA `hw:` su Linux, condiviso via CPAL.
- **Diagnostica**: codec, bit depth, sample rate, canali, dispositivo, formato di uscita,
  limitazioni del percorso, verdetto bit-perfect.
- **Automix**: BPM, tonalità (Camelot), energia, struttura; profili Smooth, DJ,
  Harmonic, Energetic, Intelligent; time-stretch WSOLA.
- **Libreria locale**: scansione, tag, artwork, ricerca, preferiti, cronologia.

## Cosa non fa (ancora)

- L'accesso con il solo cookie `media-user-token` consente il catalogo ma non la
  riproduzione: il servizio FPS richiede la sessione Store ottenuta con email e password.
- Nessun download offline persistente dei brani Apple.
- Nessun backend di media-session di sistema (MPRIS/SMTC) — è previsto.
- Atmos viene mostrato e seleso, non decodificato in multicanale.
- L'accesso di sistema ai file (`rfd`) non è collegato: l'import cartella si pilotta
  dalla configurazione.

## Requisiti

- Rust stabile ≥ 1.90.
- Windows 10/11 con MSVC, oppure Linux con le dipendenze di compilazione di `rust-glass`/WGPU e ALSA.
  Su Debian/Ubuntu:

  ```bash
  sudo apt-get install -y build-essential libasound2-dev pkg-config libxkbcommon-dev \
    libwayland-dev libxrandr-dev libx11-dev libxi-dev libxcursor-dev \
    libvulkan-dev mesa-vulkan-drivers
  ```

  (Su Fedora i pacchetti equivalenti sono `gcc`, `alsa-lib-devel`, `pkgconf-pkg-config`,
  `libxkbcommon-devel`, `wayland-devel`, `libXrandr-devel`, `libX11-devel`,
  `libXi-devel`, `libXcursor-devel`, `vulkan-loader-devel`.)
- Account Apple Music con abbonamento attivo.
- Connessione a internet al primo accesso, per il provisioning del dispositivo.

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
(Windows) o `~/.config/applemusicrust/config.toml` (Linux).

### Nota Linux: sample rate, EasyEffects e bit-perfect

In uscita condivisa l'app chiede al backend il sample rate e il formato della
sorgente, ma il suono passa comunque da PipeWire/PulseAudio. Il rate che arriva al
DAC dipende da chi gestisce il grafo:

- EasyEffects (o qualunque equalizzatore) modifica i campioni: non può essere
  bit-perfect per definizione, anche se il grafo resta a 192 kHz. In Diagnostica
  il verdetto è `non bit-perfect`, con le voci del mixer di sistema e
  dell'accesso non esclusivo.
- Un programma che cattura il monitor del DAC, per esempio GPU Screen Recorder,
  può tenere il grafo a 48 kHz: in quel caso il FiiO mostra 48 kHz anche se il
  brano è 192 kHz. Per riportare il grafo a 192 kHz si può forzare a runtime con
  `pw-metadata -n settings 0 clock.force-rate 192000` (vale fino al riavvio di
  PipeWire), oppure fissarlo in modo persistente in
  `~/.config/pipewire/pipewire.conf.d/99-samplerate.conf` con
  `default.clock.rate = 192000` e `default.clock.allowed-rates = [ 192000 ]`
  (in quel caso tutto l'audio del sistema viene risamplerato a 192 kHz).
  In alternativa, rimuovi la cattura del monitor dal programma di registrazione.
- Per il **bit-perfect** serve Uscita esclusiva (Impostazioni → Audio), il
  dispositivo `hw:` del DAC, volume al 100% e nessun DSP/EQ. Il DAC non deve
  essere tenuto aperto da PipeWire o da altri programmi, altrimenti l'apertura
  fallisce con `Device or resource busy`.

## Accedere all'account

Serve un abbonamento attivo. L'accesso consigliato usa email e password Apple ID
(SRP, con codice a due fattori se richiesto). Al primo accesso il client provisiona da
sé i profili dispositivo (`auth_device.json`, `store_device.json`) e l'identità locale
(`identity.json`), poi salva la sessione. Al primo utilizzo su un PC nuovo l'account può
occupare un ulteriore slot dispositivo.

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

Da interfaccia: **Account** nella barra superiore, inserisci email e password (e il codice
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
  am-auth        SRP, GSA/ADI, provisioning nativo, FPS
  am-catalog     facciata neutra su Apple e libreria locale
  am-local       scansione e import
  am-meta        tag e artwork
  am-platform    informazioni di piattaforma, media control
  am-ui          interfaccia rust-glass; Tokio gestisce i task asincroni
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

MIT OR Apache-2.0 per il codice del progetto. Il crate `am-fps` è un port in Rust di
parti di [kotone](https://pypi.org/project/kotone/) (MIT, WorldObservationLog); il testo
della licenza originale è in `crates/am-fps/LICENSE-kotone`. Il protocollo ADI e il
provisioning in `am-auth` derivano dal codice di
[hiro](https://github.com/WorldObservationLog/hiro) (AGPL-3.0-only): prima di
distribuire un binario che include queste parti vanno rispettati gli obblighi AGPL.
Dettagli in [LICENSE-THIRD-PARTY.md](LICENSE-THIRD-PARTY.md).

Apple Music è un marchio di Apple Inc. Questo progetto non è affiliato ad Apple.
