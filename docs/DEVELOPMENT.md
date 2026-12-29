# apple-music-rust: documentazione tecnica

Client desktop nativo per Apple Music, scritto in Rust per Windows e Linux. Il progetto
implementa catalogo, libreria, playlist, streaming Lossless/Hi-Res, FairPlay locale,
libreria locale, upload di brani custom e sincronizzazione con i servizi Apple.

> **Stato:** alpha client desktop. Architettura, configurazione, persistenza e logica di
> riproduzione sono state revisionate nel codice; i test presenti non equivalgono a una
> verifica live. Lossless, bit-perfect, account, backend audio e sincronizzazione
> cross-device vanno ritestati sul sistema e sul dispositivo di destinazione. Le parti
> di rete e DRM dipendono da servizi Apple non documentati in modo stabile. Questo documento
> è la fonte di progetto consolidata; le vecchie note di sessione sono state rimosse dopo
> il trasferimento delle informazioni tecniche utili.

## Panoramica

- **Catalogo Apple Music:** ricerca, home, album, artisti, playlist, stazioni,
  raccomandazioni, libreria, preferiti, valutazione e testi sincronizzati.
- **Audio:** streaming HLS/fMP4, selezione della resa dal manifest, decifratura
  FairPlay in Rust, decodifica ALAC/AAC e uscita WASAPI, ALSA o CPAL.
- **Qualità misurata:** codec, sample rate, bit depth e canali vengono letti dal
  manifest o dal file; i fallback per group ID sconosciuti sono segnalati più sotto.
- **Bit-perfect:** obiettivo solo quando il percorso è esclusivo, il formato coincide
  e non vengono applicati volume digitale, DSP o resampling; il verdetto va verificato
  sul backend specifico, soprattutto ALSA.
- **AutoMix:** i due brani vengono analizzati per intero (tempo, battute, tonalità,
  struttura, parti cantate) e uniti con un passaggio preparato in anticipo: scambio dei
  bassi, filtri, loop, riverbero, tempo e tonalità che cambiano poco alla volta. Si sceglie
  nelle Impostazioni, insieme alla dissolvenza; all'inizio è spento. I passaggi durano
  circa 20 secondi, oppure 10 o 30 con la durata breve o lunga.
- **Libreria locale:** scansione, metadati, artwork, brani custom, playlist e coda.
- **Cloud:** upload diretto dei brani custom, download/aggiornamento della libreria,
  pin e riordino delle playlist tramite REST e DAAP.
- **Interfaccia:** desktop `rust-glass`, miniplayer, menu contestuali, conferme di
  eliminazione, notifiche e persistenza dello stato della finestra/riproduzione.

### Limiti attuali

- Il solo cookie `media-user-token` può bastare per alcune letture del catalogo, ma non
  per tutto il percorso FairPlay: il login Store completo è necessario per la
  riproduzione e per i flussi cloud che lo richiedono.
- I download offline persistenti dei brani Apple sono implementati con registro locale, dimensione, eliminazione e progress; la riproduzione offline e i download di playlist vanno ritestati sul sistema di destinazione.
- Atmos viene riconosciuto e selezionato come resa, non decodificato in multicanale.
- I controlli multimediali di sistema ci sono su Windows (SMTC), non ancora su Linux (MPRIS).
- Le API private e i protocolli osservati possono cambiare senza preavviso.

## Requisiti

- Rust stabile con versione minima dichiarata nel workspace: **1.90**.
- Windows 10/11 con toolchain MSVC, oppure Linux con le dipendenze di build di ALSA,
  `rust-glass` e WGPU.
- Account Apple Music con abbonamento attivo per le funzioni che richiedono account.
- Connessione di rete al primo accesso e per il provisioning del dispositivo.

Su Debian/Ubuntu, le dipendenze tipiche sono:

```bash
sudo apt-get install -y build-essential libasound2-dev pkg-config libxkbcommon-dev \
  libwayland-dev libxrandr-dev libx11-dev libxi-dev libxcursor-dev \
  libvulkan-dev mesa-vulkan-drivers
```

Su Fedora usare i pacchetti equivalenti per GCC, ALSA, pkg-config, X11/Wayland e
Vulkan. La CI usa Windows e Ubuntu e installa le stesse classi di dipendenze.

## Build e avvio

Dal repository:

```bash
cargo build --release -p am-app
```

Su Windows è disponibile anche il launcher:

```bat
avvia.cmd
```

Su Linux il binario si trova in `target/release/apple-music-rust`; il pacchetto
tarball può essere generato con:

```bash
./scripts/package-linux.sh [versione]
```

Il workspace usa `rust-glass` locale tramite `[patch.crates-io]` in `Cargo.toml`.
SQLite è compilato con feature bundled; non serve un database esterno.

### Percorsi di runtime

`am-config::Paths::resolve()` è l'unica fonte autorevole per i percorsi. L'applicazione
crea le directory necessarie e usa:

| File/directory | Contenuto |
|---|---|
| `config.toml` | configurazione TOML |
| `session.json` e file di sessione Store/ADI | credenziali e stato del dispositivo, locali |
| `tokens/` | cache dei token |
| `artwork/` | cache delle copertine |
| `logs/` | log dell'applicazione |
| database SQLite | libreria, cronologia, preferiti e cache di analisi |

I file di sessione, cookie, token e profili dispositivo non devono essere committati.

## Comandi del binario

```text
apple-music-rust [opzioni]
```

| Opzione | Funzione |
|---|---|
| `--login` | salva una sessione da cookie; per FairPlay serve il login Store completo |
| `--cookie <valore>` | fornisce il valore del cookie `media-user-token` |
| `--cookie-file <file>` | importa un export cookie in formato Netscape |
| `--login-password` | accesso Apple ID con email e password; 2FA quando richiesto |
| `--email <email>` | email per `--login-password` |
| `--whoami` | verifica la sessione salvata |
| `--logout` | elimina la sessione salvata |
| `--devices` | elenca le uscite audio e i formati dichiarati |
| `--exclusive` | forza l'accesso esclusivo con `--play` o per l'enumerazione |
| `--scan <testo>` | mostra la qualità reale dei primi risultati |
| `--search <testo>` | cerca nel catalogo con la sessione salvata |
| `--lyrics <id>` | verifica il testo di un brano |
| `--probe <id>` | prova decifratura, decodifica e misura PCM su un brano |
| `--play <id>` | riproduce un brano sul motore reale per N secondi |
| `--play-file <path>` | riproduce un file locale per N secondi |
| `--seconds <n>` | durata delle sonde; default 2 per `--probe`, 8 per `--play` |
| `--storefront <XX>` | forza lo storefront, per esempio `it` |
| `--version`, `-V` | stampa la versione |
| `--help`, `-h` | mostra l'aiuto |

Esempi:

```bash
apple-music-rust --login --cookie-file cookies.txt
apple-music-rust --login-password --email utente@esempio.invalid
apple-music-rust --whoami
apple-music-rust --probe <id-brano> --seconds 3
apple-music-rust --play-file <percorso-file>
```

Non incollare credenziali reali in documenti, issue, log o commit.

## Configurazione

Il file è opzionale. Se manca o non è leggibile/valido, il programma usa i default e
segnala un avviso. Le chiavi sconosciute sono generalmente respinte: un refuso non
viene ignorato silenziosamente. Il loader rimuove però le vecchie chiavi
`engine`, `key_source` e `wrapper_url` per compatibilità con le configurazioni storiche.
Il schema tipizzato è in `crates/am-config/src/lib.rs`; `docs/config.example.toml` è un
esempio completo dello schema, con le chiavi opzionali commentate. I default qui sotto
sono quelli dello schema Rust.

### `[audio]`

| Chiave | Default | Significato |
|---|---|---|
| `output_mode` | `shared` | `shared` per mixer di sistema; `exclusive` per bit-perfect |
| `mode` | `pure-lossless` | `pure-lossless` senza DSP oppure `automix` |
| `volume` | `1.0` | guadagno digitale; 1.0 non altera i campioni |
| `volume_step` | `0.05` | incremento per rotellina del mouse o scorciatoia; normalizzato fra 0.01 e 0.5 |
| `device` | `None` | nome stabile del dispositivo; il default del schema è `None` |
| `buffer_frames` | `2048` | frame anticipati dal decoder; normalizzato fra 64 e 65536 |
| `allow_conversion` | `true` | consente conversione quando sorgente e dispositivo differiscono |
| `exclusive_fallback` | `true` | degrada a shared se l'apertura esclusiva fallisce |
| `minimum_tier` | `None` | tetto minimo opzionale per la selezione della resa |
| `resume_last_queue` | `true` | riprende la coda all'avvio |
| `transition` | `none` | passaggio tra i brani: `none`, `fade` oppure `auto-mix` |
| `fade_secs` | `6.0` | durata della dissolvenza; normalizzata fra 1 e 12 |
| `mix_length` | `medium` | durata dei passaggi di AutoMix: `short` (circa 10 secondi), `medium` (20) oppure `long` (30) |

### `[apple_music]`

| Chiave | Default | Significato |
|---|---|---|
| `storefront` | `None` | storefront automaticamente rilevato oppure valore esplicito |
| `language` | `en-US` | lingua dei metadati, parametro `l=` |
| `download_concurrency` | `4` | concurrency dei download a byte range |
| `token_refresh_skew` | `600` | secondi di anticipo per il refresh del developer token |
| `prefer_high_res` | `true` | preferisce la resa Hi-Res annunciata |
| `cache_track_in_ram` | `false` | mantiene in RAM i segmenti del brano corrente per il seek |

### `[automix]`

| Chiave | Default | Significato |
|---|---|---|
| `enabled` | `true` | abilita le transizioni |
| `profile` | `intelligent` | profilo di automix |
| `crossfade_secs` | `6.0` | sovrapposizione in secondi; normalizzata fra 0 e 30 |
| `beat_match` | `true` | segue il tempo del brano seguente |
| `max_tempo_delta` | `0.06` | variazione massima del tempo come frazione |
| `harmonic_only` | `false` | limita il mix a tonalità compatibili |
| `prefetch_analysis` | `true` | analizza in background quando un brano entra in coda |

### `[library]`

| Chiave | Default | Significato |
|---|---|---|
| `folders` | `[]` | cartelle da scansionare |
| `watch` | `false` | observa le cartelle per modifiche |
| `extensions` | `flac`, `alac`, `m4a`, `mp3`, `aac`, `wav`, `aiff`, `ogg`, `opus` | estensioni importate |
| `min_file_bytes` | `4096` | ignora file più piccoli |
| `import_sample_kind` | `s16` | formato PCM dichiarato per l'import; i valori serializzati sono in kebab-case |

### `[ui]`

| Chiave | Default | Significato |
|---|---|---|
| `dark` | `false` | tema scuro |
| `scale` | `1.0` | scala dell'interfaccia |
| `show_diagnostics` | `false` | mostra la diagnostica |
| `debug` | `false` | statistiche audio live |
| `row_height` | `36.0` | altezza delle righe |
| `playlist_sort` | `{}` | ordinamento persistente per playlist, come `id:direzione` |

**Una chiave dichiarata non garantisce un consumer completo.** La revisione statica non ha
trovato un uso attivo in tutti i percorsi per `audio.mode`, `audio.allow_conversion`,
`audio.minimum_tier`, `apple_music.download_concurrency`,
`apple_music.token_refresh_skew`, `apple_music.prefer_high_res`, i dettagli di
`automix` oltre a `enabled`/`profile`, `library.folders`, `library.watch`,
`library.import_sample_kind`, `ui.scale`, `ui.row_height` e `ui.show_diagnostics`.
Considerare questi campi come schema/impostazioni da verificare prima di basarci su di
essi. Non confondere una stringa vuota per `device` con l'assenza della chiave.

### Variabili di ambiente e override diagnostici

Le variabili principali sono:

- `AM_LOG`: filtro dei log; `AM_DEBUG`: attiva output diagnostico aggiuntivo.
- `AM_PASSWORD`: password per il login headless; preferire il prompt interattivo.
- `AM_COOKIE`, `AM_COOKIE_FILE`, `AM_TOKEN_FILE`, `AM_SESSION`: import/export di
  credenziali e sessioni per test; sono sensibili.
- `AM_DAAP_BASE`, `AM_DAAP_DUMP_DIR`, `AM_DUMP_DIR`, `AM_DUMP_REQ`, `AM_BODY_FILE`:
  override e dump per i probe di rete; i dump possono contenere dati sensibili.
- `AM_CUID`, `AM_LIBRARY_PERSISTENT_ID`, `AM_TRACK_PERSISTENT_ID`, `AM_ALBUM_ID`,
  `AM_RESUME_UPLOAD_URL`, `AM_RESUME_UPDATE_ID`: override degli identificatori per test
  cloud; non committare valori reali dell'account.
- `AM_SAP_SIG_BODY`, `AM_NO_SAP`, `AM_FP_FILE`: override del percorso di firma/FairPlay
  per diagnostica.
- `AM_GAPLESS_DURATION`, `AM_GAPLESS_DELAY`, `AM_GAPLESS_DRAIN`, `AM_GAPLESS_RESYNCH`:
  override dei parametri gapless per test.
- `AM_ARTIST`, `AM_COVER_MP4`: input di esempio per probe UI/motion.

Le variabili di test presenti nei singoli moduli sono documentate nei commenti del
codice. Non trasformarle in credenziali versionate.

## Architettura del workspace

Le dipendenze puntano verso il basso: nessun crate conosce un livello superiore.

```text
am-app
 └── am-ui
      └── am-catalog ──> am-applemusic ──> am-fps
           │                  └──────────> am-auth
           │                  └──────────> am-audio ──> am-output
           └── am-db              └──────> am-analysis / am-automix
 └── am-platform / am-config / am-meta / am-local / am-cloudsync
```

| Crate | Responsabilità |
|---|---|
| `am-core` | modello di dominio, identificatori, codec, sample rate e tier di qualità |
| `am-config` | configurazione tipizzata, normalizzazione e percorsi |
| `am-db` | SQLite per libreria, cronologia, preferiti e cache |
| `am-fps` | FairPlay Streaming: SPC v2, CKC, TLLV, `cbcs` |
| `am-auth` | Apple ID/SRP, GSA/ADI, provisioning, Store session, SAP e FPS |
| `am-applemusic` | client API, manifest HLS, streaming, chiavi, testi e artwork |
| `am-cloudsync` | bag, SGCourier/UCGovernor, DAAP, upload e sync cloud |
| `am-output` | dispositivi, WASAPI esclusivo, ALSA `hw:` e CPAL shared |
| `am-audio` | decoder, ring buffer, deck, trasporto, gain e diagnostica |
| `am-analysis` | BPM, beat, tonalità, energia, loudness e struttura |
| `am-automix` | scelta del passaggio tra due brani e resa del suo audio |
| `am-catalog` | faccia neutra fra UI, Apple e libreria locale |
| `am-local` | scansione e brani custom locali |
| `am-meta` | tag e artwork tramite `lofty` |
| `am-platform` | piattaforma e hook media-session |
| `am-ui` | interfaccia `rust-glass`, servizi asincroni e stato UI |
| `am-app` | binaire, argomenti, runtime Tokio e wiring dei servizi |
| `am-tests` | test di integrazione fra crate |

Regole importanti:

- La UI usa l'API di controllo del motore attraverso `Services` e consuma `Event`;
  resta separata dai dettagli di provider/rete, ma non è disconnessa da `Engine`.
- `am-audio` non dipende da `am-applemusic`; una sorgente audio espone `TrackSource`.
- `am-automix` sceglie un `Mix` e ne prepara l'audio, non tocca il dispositivo.
- `am-db` non contiene la logica di riproduzione.
- `thiserror` è usato nei crate di libreria; `anyhow` è riservato al binario.

### Threading, stato e cache

- Il loop UI Tokio usa un tick di circa 80 ms. Il motore ha un control loop, un thread
  decoder per deck e un callback di output; rete e lavoro bloccante non devono essere
  eseguiti nel callback audio.
- Lo snapshot account è pianificato al massimo ogni cinque secondi, solo con account
  connesso e senza una snapshot già in corso. I contatori di generazione scartano risposte
  obsolete; playlist, libreria e preferiti sono richiesti solo quando servono alla
  schermata. I pin DAAP sono preferiti al fallback REST e una lettura fallita non cancella
  i pin già visualizzati.
- `ui-state.json` contiene finestra, route, coda/indice, brano corrente, posizione,
  shuffle, repeat e trasporto. I salvataggi usano file temporaneo e rename; il volume
  resta in `config.toml` come `audio.volume`. `audio.resume_last_queue` controlla il
  ripristino audio, non la persistenza di finestra/route.
- La cache artwork su disco usa nomi con hash e file temporanei; la pulizia all'avvio
  limita la cache agli ultimi 200 MiB. La cache RAM dei segmenti è opt-in e non ha un limite
  di byte esplicito: può crescere senza controllo, soprattutto con Hi-Res.

## Riproduzione e backend audio

```text
UI: play(track)
  ├─ locale  → Engine::load_file
  └─ Apple   → AppleTrackSource::open
                 ├─ song(id) → enhancedHls
                 ├─ select_rendition → resa misurata
                 ├─ FPS/CKC → chiave e IV
                 ├─ init + segmenti HLS/fMP4
                 ├─ parse_fragment + cbcs
                 └─ frammenti in chiaro su un canale limitato
Engine::load(source)
  ├─ diagnostics::plan
  ├─ ensure_sink → WASAPI / ALSA / CPAL
  ├─ decoder thread → ring buffer lock-free
  └─ packer → volume, crossfade, conversione finale
```

| Piattaforma | Condiviso | Esclusivo/bit-perfect |
|---|---|---|
| Windows | CPAL → WASAPI shared | WASAPI event-driven exclusive |
| Linux | CPAL → PipeWire/PulseAudio | ALSA `hw:` diretto |
| Altri | CPAL shared | non disponibile |

Note operative:

- WASAPI shared e PipeWire/PulseAudio shared non sono bit-perfect per definizione.
- Su Windows 24 bit usa un contenitore a 32 bit con `wValidBitsPerSample = 24`.
- Su Linux `hw:` bypassa il plug layer; il rate effettivamente negotiato viene letto
  dal driver e mostrato nella diagnostica.
- Un underrun ALSA (`EPIPE`) viene recuperato con `snd_pcm_prepare`.
- `PathReport::is_bit_perfect` richiede formato identico, percorso intatto, accesso
  esclusivo e assenza di limitazioni. Nel codice attuale `Event::Stats.bit_perfect` è
  calcolato dalle sole capacità dei sink e `AlsaSink::caps()` dichiara alcuni valori
  `true` in modo statico: il badge non va preso come prova end-to-end, specialmente ALSA.
- Il guadagno diverso da unità è una limitazione prevista; il backend ALSA esclusivo non
  consuma attualmente `OpenRequest.volume`. Il controllo volume UI è 0.0–1.0, mentre il
  motore interno applica un limite 0.0–4.0: verificare il comportamento sul dispositivo.
- Il seek e il cambio di formato ricostruiscono lo stato necessario; il resampler ha
  una cronologia limitata e non accumula padding a ogni callback.
- La modalità `cache_track_in_ram` è opzionale, non ha un limite di byte esplicito e
  può aumentare la memoria, soprattutto con Hi-Res.
- Con AutoMix il passaggio è già pronto prima di essere ascoltato: `Engine::queue_blend`
  lo mette al posto della fine del brano, nel punto esatto, e poi prosegue con il brano
  seguente. Se non è pronto in tempo lo sostituisce una dissolvenza breve.

## Protocolli e endpoint Apple Music

Questa sezione raccoglie i dettagli tecnici non sensibili trovati nel progetto.
**I valori delle credenziali non sono inclusi.** Per l'implementazione esatta fare
riferimento ai moduli indicati.

### Catalogo REST

Il client usa come default `https://amp-api.music.apple.com` perché espone le estensioni
del web player, tra cui `extendedAssetUrls` e lingua localizzata. L'host pubblico
documentato è `https://api.music.apple.com`.

| Superficie | Esempio di percorso |
|---|---|
| Account/storefront | `GET /v1/me/storefront` |
| Ricerca | `GET /v1/catalog/{storefront}/search` con `term`, `types`, `limit`, `l` |
| Suggerimenti | `GET /v1/catalog/{storefront}/search/suggestions` |
| Brano | `GET /v1/catalog/{storefront}/songs/{id}` |
| Album | `GET /v1/catalog/{storefront}/albums/{id}` |
| Artista | `GET /v1/catalog/{storefront}/artists/{id}` |
| Top songs | `GET /v1/catalog/{storefront}/artists/{id}/view/top-songs` |
| Playlist catalogo | `GET /v1/catalog/{storefront}/playlists/{id}` |
| Editorial/home | `GET /v1/editorial/{storefront}/groupings` |
| Charts | `GET /v1/catalog/{storefront}/charts` |
| Libreria brani | `GET /v1/me/library/songs` |
| Libreria playlist | `GET /v1/me/library/playlists` |
| Aggiunta alla libreria | `POST /v1/me/library` |
| Rimozione brano | `DELETE /v1/me/library/songs/{id}` |
| Playlist library | `GET /v1/me/library/playlists/{id}` |
| Brani di playlist | `GET /v1/me/library/playlists/{id}/tracks` |
| Pin | `GET /v1/me/library/pins`, `POST`/`DELETE` e move su `/pins/{id}` |
| Preferiti/valutazione | `/v1/me/ratings/songs` e `/v1/me/ratings/songs/{id}` |
| Recenti/raccomandazioni | `/v1/me/recent/played`, `/v1/me/recommendations` |
| Testi | `/v1/catalog/{storefront}/songs/{id}/syllable-lyrics` oppure `/lyrics` |
| Stazioni | `GET /v1/catalog/{storefront}/stations/{id}` per **Crea stazione**; `/v1/me/stations/next-tracks/{id}` per i brani; `/v1/me/recent/radio-stations` per la cronologia radio |

Le risposte sono incartate in `data`/`results`; la paginazione usa i campi `next`,
`offset` o `cursor`. I tipi `songs` e `library-songs` non vanno confusi: i brani custom
cloud usano l'ID REST opaco della libreria.

Il metodo client `/v1/me/favorites` esiste nel codice, ma una nota live storica registra
un 404: non considerarlo la fonte affidabile dei preferiti. Il percorso di sync attuale
deriva i preferiti dalle valutazioni positive dei brani.

Header tipici:

- `Authorization: Bearer <developer-token>`;
- `Cookie: media-user-token=<...>; itcouid=<storefront>` per le richieste account;
- `Origin: https://music.apple.com` e un User-Agent compatibile con il web player;
- `Accept: application/json`.

Il client rinnova il developer token prima della scadenza. Su `401` prova un refresh;
`429` e `5xx` usano backoff; `404` viene restituito senza retry cieco.

### Login, token e provisioning

Esistono due flussi distinti:

- **Web player (`am-applemusic`):** `GET https://music.apple.com`, scoperta del bundle
  JS `assets/index~*.js`, estrazione/rinnovo del JWT developer token e importazione del
  cookie `media-user-token` da header o file Netscape.
- **Nativo (`am-auth`):** SRP-6a su `idmsa.apple.com`, con endpoint
  `/appleauth/auth/signin/init`, `/appleauth/auth/signin/complete` e, se necessario,
  `/appleauth/auth/verify/trusteddevice/securitycode`; scambio tramite GSA
  (`gsa.apple.com/grandslam/GsService2` e `/lookup`), Store native/fast
  (`auth.itunes.apple.com/auth/v1/native` e `/fast`) e
  `play.itunes.apple.com/.../createMusicToken`. Lo scambio della sessione Store è
  gestito da questi moduli.

Il provisioning crea o riutilizza `identity.json`, `auth_device.json` e
`store_device.json` senza sovrascrivere i profili esistenti. La bag versionata è
`https://init.itunes.apple.com/bag.xml` (il codice usa la variante `?ix=6`). Le sessioni
vengono salvate con file temporaneo e ridenominazione; su Unix i permessi sono solo del
proprietario, mentre sui sistemi non Unix si ereditano gli ACL del profilo utente.

I nomi dei campi osservati comprendono `guid`, `dsid`/`dsPersonId`, `assertion`,
`storefront`, `cuid`, `media-user-token` e `itcouid`. I valori non vanno copiati qui.

### Streaming HLS e FairPlay

Il percorso principale è nativo Rust; `webPlayback` è anche un fallback per brani di
libreria/custom che non passano dal percorso catalogo. Alcuni asset custom possono
essere restituiti come file non protetti, quindi non ogni brano usa necessariamente
lo stesso servizio di chiavi FPS.

```text
catalogo → manifest enhancedHls → fMP4 → SPC v2 → CKC → AES-128-CBC cbcs → decoder
webPlayback (fallback library/custom) → asset/key source appropriato → decoder
```

Endpoint e primitive rilevanti:

- `https://play.itunes.apple.com/WebObjects/MZPlay.woa/wa/webPlayback`;
- `https://play.itunes.apple.com/WebObjects/MZPlay.woa/music/fps`;
- `https://s.mzstatic.com/skdtool_2021_certbundle.bin`;
- `https://s.mzstatic.com/sap/setupCert.plist` e
  `https://s.mzstatic.com/content/sign-sap-setup-cert.plist`;
- `https://fpinit.itunes.apple.com/v1/signSapSetup` e la variante `/legacy`;
- manifest HLS con `EXT-X-MEDIA`, `EXT-X-KEY`, `EXT-X-MAP`, `EXT-X-BYTERANGE`;
- SPC v2, CKC, TLLV, RSA-OAEP-SHA256, `KDGenMovieId` e decifratura `cbcs`
  (AES-128-CBC con sottocampioni).

Il parser riconosce le famiglie di group ID come `audio-alac-stereo-<rate>-<depth>`,
`audio-stereo-<bitrate>`, `audio-atmos-ec3-*` e varianti AAC. I suffissi di chiave
osservati sono `c22` per AAC, `c23` per ALAC, `c24` per Atmos/downmix/binaurale e `c6`
per il contesto preshare. Per i group ID sconosciuti il codice corrente può applicare
un fallback AAC: la correttezza del badge va quindi verificata sul manifest reale,
non data per scontata. SAP è usato in modo specifico per piattaforma/richiesta, non
universalmente su ogni richiesta di playback. Questi sono dettagli del parser, non
chiavi da pubblicare.

Non serve Python, un wrapper HTTP o un servizio esterno di chiavi nel percorso attuale.
Le vecchie note su wrapper/Temari/preshare sono storiche e non descrivono l'implementazione
corrente.

### Bag, SGCourier e upload della libreria

Il flusso cloud attivo è in `am-cloudsync/src/sgcourier.rs`; `upload_track` ne è il
wrapper pubblico. L'attivazione della cloud library usa anche
`https://buy.itunes.apple.com/commerce/music/cloudLibrary/enable`. La base attiva è
`https://genius-3.itunes.apple.com`; i vecchi `requestLibraryUpdate` e
`checkUpdateProcessingStatus` restano soprattutto in codice diagnostico/storico.

Sequenza implementata:

1. caricamento della sessione/dispositivo salvati e aggiornamento della sessione Store
   a miglior sforzo;
2. `GET https://init.itunes.apple.com/bag.xml?ix=6` e cloud info;
3. setup SAP/anisette opzionale; se fallisce si continua senza firma e si disattiva il
   flag di capacità di firma;
4. a miglior sforzo `SGCourier/shouldPreFingerprint/`, poi, se serve,
   `WebObjects/UCGovernor.woa/wa/requestCloudLibraryUpdate`;
5. `updateLibrary` sul servizio di upload indicato dal bag/risposta, con plist gzip;
6. `checkCloudUpdateStatus` e polling con rispetto di `retry-in-ms` e deadline;
7. opzionale `getLibraryUpdateResponse`, poi `SGCourier/downloadRequests`;
8. azioni server-driven `hash-track`, `prepare-fingerprint`, `upload-fingerprint`,
   `prepare-track`, `upload-track`, `complete`;
9. PUT presigned degli asset audio/artwork/fingerprint e report su
   `SGCourier/uploadResponses`;
10. successo solo dopo `all-work-completed`.

**Stato sperimentale:** il fingerprint di default è sintetico (`synthetic_fingerprint`),
con override file per test; non è stabilito qui un generatore Gracenote nativo completo.
Le vecchie note riportano upload live riusciti, ma non sono una verifica corrente:
servono un test controllato con account e file reali prima di considerare la
functionalità pronta per la produzione.

Campi e costanti non sensibili del corpo includono `auto-update`,
`cloud-incremental-update`, `cloud-manual-update`, `cuid`, `incremental`,
`itunes-match-protocol-version`, `itunes-platform`, `itunes-version`, `library-name`,
`machine-name`, `min-compatible-version`, `min-itunes-match-compatible-version`,
`num-tracks`, `protocol-version`, `signature-generation-capable`, `sims-are-optional`,
`troveid`, `update-id`, `persistent-library-id` e `tracks`.

Il corpo è generalmente plist XML compresso gzip; la firma `X-Apple-ActionSignature`
è calcolata sul corpo esatto inviato, non su una versione semanticamente equivalente.
Le date plist vengono troncate ai secondi. Lo SHA256 di `hash-track` segue la distinzione
osservata fra frame audio e tag ID3v2, mentre MD5, `file-size` e il PUT coprono l'intero
file. Gli asset presigned usano firma AWS SigV4 e host `store-*.blobstore.apple.com`.

Gli stati di risposta e i retry sono gestiti dal codice; non reinterpretare un codice
HTTP come conferma che l'upload sia finito.

### Playlist REST

`am-applemusic/src/playlist_edit.rs` implementa:

- `POST /v1/me/library/playlists` per creare;
- `POST /v1/me/library/playlists/{id}/catalog` per la relazione catalogo;
- `POST /v1/me/library/playlists/{id}/tracks` per aggiungere un brano;
- `DELETE /v1/me/library/playlists/{id}/tracks` per rimuovere le occorrenze;
- `PUT /v1/me/library/playlists/{id}/tracks` per sostituire l'ordine completo
  (prepend/riordino);
- `DELETE /v1/me/library/playlists/{id}` per eliminare.

La selezione del tipo è `library-songs` per gli ID library e `songs` per il catalogo.
Prepend e riordino leggono la playlist esistente e riscrivono l'ordine completo; la
paginazione segue i link `next` con retry per i 404 transitori. I pin REST usano
`GET`/`POST`/`DELETE /v1/me/library/pins...`; la creazione è asincrona con `202 Accepted`.

### DAAP, playlist e pin

L'app richiede DAAP: senza una connessione riuscita mostra solo l'accesso (credenziali
rifiutate) o una pagina per riprovare (rete). Dopo la prima connessione riuscita un'interruzione
di rete non chiude l'app. La sessione Store Windows con i suoi cookie nasce all'accesso e viene
rinnovata solo quando il server la rifiuta: PET e `passwordToken` sono monouso, quindi non va
mai rinnovata una sessione ancora valida.

Base DAAP:

```text
https://librarydaap.itunes.apple.com/WebObjects/MZDaap.woa/daap
```

Endpoint utilizzati:

```text
POST /update
POST /databases/1/containers
POST /databases/1/containers/{miid}/items
POST /databases/1/items
POST /databases/1/pins
POST /databases/1/edit
```

I probe di sola lettura includono anche `/server-info` e `/databases/1/items`; la scrittura
pin/playlist passa da `/databases/1/edit`.

Le letture usano i campi form `session-id=0`, `revision-number=1`, `delta=0`; `/pins`
usa anche `type=music` e `meta=all`. La mappatura degli identificatori è:

- `ulid`: ID REST della playlist;
- `miid`: ID numerico cloud usato negli edit DMAP;
- `mper`: persistent ID a 64 bit;
- `minm`: nome della playlist.

L'envelope degli edit usa i tag `ajne`, `mstc`, `mlid`, `musr`, `mbcl` e le operazioni
`ajna` (append/pin), `ajnd` (unpin/delete), `ajnm` (move), `ajpn` (action update).
I campi rilevanti sono `miid`, `mikd`, `ajlp`, `ajli`, `ajpt`; la risposta attesa è
`ajns` con `mstt=200`.

Per ogni append e per ogni move va generato un **nuovo UUID** per `ajlp`: riusare il
`positionUUID` dello snapshot può produrre una risposta di successo senza effetto.
Per move in cima si usa `ajpt=1`; per move dopo un altro pin si usa `ajli` con il
location UUID del pin precedente. Dopo la scrittura il client rilegge lo snapshot DAAP.

### Stazioni MusicKit

- Il comando **Crea stazione** segue l'azione del web originale: per un brano
  catalogo usa l'ID deterministico `ra.<id catalogo>` e legge
  `GET /v1/catalog/{storefront}/stations/{id}`. Non usa
  `/v1/me/stations/continuous`, che serve invece all'autoplay della coda, e non
  aggiunge il brano alla libreria.
- La risorsa Apple fornisce nome, artwork e `playParams.stationHash`. La
  riproduzione usa `/v1/me/stations/next-tracks/{id}` e registra il container
  radio con `station-id`, `station-personalized-id`, `station-hash` e
  `radio-adam-id`; il refresh della shelf recente aggiorna Home/Radio →
  **Ascoltati di recente**, dove la stazione è visibile anche dagli altri client.
- Il vecchio flusso DAAP sotto resta disponibile per le stazioni Genius già
  presenti e per la compatibilità; non è il percorso del comando **Crea stazione**.

### Stazioni Genius DAAP (compatibilità)

- La creazione DAAP usa `AddPlaylists` (`meba`) con `mikd=1`, tracker `mlcl/mlit`,
  `aePK=3`, `aePD`, `aeGS/miid` e `mida` vuota per gli item espliciti.
- Il seed deve essere un brano della libreria Apple: il client risolve un ID
  catalogo nel corrispondente `i.*` con letture esistenti, poi usa il `miid`
  numerico. Non aggiunge automaticamente il brano alla libreria.
- `aePD` è un binary plist con `isDefaultSmartPlaylist`, `smartInfo` di 112 byte
  e `geniusSeedTrackIDs`. I tag `aePs`/`aePr` sono distinti da `aepd` (minuscolo)
  e da `aePD` (maiuscolo); il builder usa i valori del blocco nativo azzerato
  (`aePs=8`, `aePr=0`).
- L'eliminazione usa `DeletePlaylists` (`mebr`) con `mikd=1` e gli ID cloud
  `miid` piatti in `mida`; la UI controlla `aePK=3` prima di eliminare.
- La lettura delle stazioni usa `/databases/1/containers/{miid}/items` (root
  `apso`, solo ID `miid`) e `/databases/1/items` (root `adbs`, metadati e mapping
  `ulid`/`miid`). Il server ignora offset/limit su questi endpoint: gli ID sono
  cache shared nel `Catalog` e paginati localmente a 10. Alla fine viene chiesto
  un refresh; se il server restituisce lo stesso elenco, il client ruota sulla
  cache invece di fermarsi o ripetere richieste vuote, mentre un elenco nuovo
  riparte dalla nuova generazione. Un refresh vuoto conserva l'ultimo elenco
  utilizzabile.
- I brani DAAP mantengono `ulid` `i.*` e usano il resolver webPlayback già
  presente. La creazione e la delete sono state validate live con cleanup; il
  comportamento di continuazione con un elenco Genius invariato va ancora
  validato sul client di destinazione. `NewGeniusPlaylist` nativo (`0x3f5`) resta
  uno stub e il comando originale `Create Station` MusicKit `ra.*` non va confuso
  con questo flusso.

### Artwork, testi e emoji

- Le copertine Apple usano URL con segnaposto `{w}x{h}` e formato `{f}`; il client
  sostituisce dimensioni/formato e mantiene una cache su disco.
- I testi Apple sono TTML; `am-applemusic/src/lyrics.rs` converte anche in LRC.
- `assets/fonts/AppleColorEmoji.ttf` è un font Apple non ridistribuibile ed è ignorato
  da Git. Il build usa il font locale se presente; non forzare l'aggiunta a Git.
- `vendor/rust-glass` contiene la UI e la propria documentazione/licenze.

## Libreria locale, custom e sincronizzazione

- `am-local` scansiona le cartelle, legge i tag con `am-meta` e crea o aggiorna le righe
  SQLite senza seguire loop di symlink; l'uso delle singole chiavi `library` è
  richiamato nell'avvertenza di configurazione.
- I brani custom locali e cloud hanno un modello comune in `am-catalog`: titolo, artista
  e durata vengono usati per il gemello cloud; per i custom si accetta una tolleranza
  di durata di circa 3 secondi quando i metadati artista sono incompleti o diversi.
- L'upload custom non usa la corrispondenza: il file viene caricato direttamente nel flusso
  SGCourier. È un percorso sperimentale: il completamento richiede `all-work-completed`
  e una verifica live prima di garantire la disponibilità nelle playlist cloud.
- La sincronizzazione account copre playlist, pin, libreria cloud e preferiti. I aggiornamenti
  devono preservare le righe locali e non cancellare dati solo perché una risposta cloud
  è parziale.
- Le operazioni di eliminazione/rimozione dalla libreria richiedono conferma nell'UI;
  le azioni di playlist e coda hanno notifiche e menu contestuali coerenti.

## Stato UI e comportamento implementato

- Persistenza di dimensione finestra, pagina, coda, posizione e trasporto; il volume è
  salvato in `config.toml` come `audio.volume`, non in `ui-state.json`.
- Ripristino della sessione audio senza far avanzare la coda per eventi di fine brano
  prematuri; all'avvio il brano ripristinato parte in pausa e un'azione esplicita annulla
  il ripristino.
- La coda supporta aggiunta, inserimento successivo, inserimento casuale, rimozione dei
  brani upcoming, shuffle e repeat Off/All/One; solo `All` fa wrapping e `One` ripete il
  brano corrente. Fino a tre brani consecutivi falliti vengono saltati prima di fermare
  con un errore.
- Icona dell'applicazione incorporata in `crates/am-ui/assets/app-icon.png`.
- Etichetta audio delle righe locali basata sulla misura reale del file, non sul nome.
- Menu contestuali sul miniplayer e chiusura del menu precedente quando se ne apre un
  altro; azioni di eliminazione in basso e in rosso con conferma.
- Notifiche popup `rust-glass` per aggiunta, rimozione, spostamento e altre azioni.
- Copertina piccola e indicatore pin per le playlist pinnate nella barra di navigazione.
- Volume controllabile con la rotellina del mouse e passo configurabile in `[audio]`.
- Indicatore del brano in riproduzione nella lista e gestione della coda quando si
  termina l'ultimo brano.

Questi comportamenti sono implementati in `am-ui`; le prove visive sul dispositivo
restano una verifica separata dai test automatici.

## Test e diagnostica

Comandi standard:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace
cargo build --release -p am-app
```

La CI (`.github/workflows/ci.yml`) esegue fmt, clippy, test e build release su Windows
e Linux.

Test importanti:

- `am-audio/tests/transport.rs`: trasporto, seek, gapless, ripristino e percorso sample-exact.
- `am-audio/tests/realtime_alloc.rs`: allocazioni nel percorso real-time.
- `am-tests/tests/library_flow.rs`: scansione, catalogo e motore.
- `am-tests/tests/ui_playback.rs`: stato UI, fine coda, recupero dei controlli e etichetta.
- Test unitari in `am-fps`, `am-applemusic`, `am-cloudsync`, `am-config` e `am-ui` per
  parser, protocolli, cache e comportamento delle playlist.

### Livello di evidenza

- **Verificato nel codice:** struttura dei crate, schema di configurazione, backend,
  sorgenti audio, coda, persistenza UI, cache e logica di sincronizzazione.
- **Test presenti:** i file elencati sopra; la loro esistenza non significa che sono stati
  rieseguiti in questa sessione di cleanup.
- **Verifiche live precedenti:** login/provisioning, Lossless/Hi-Res, bit-perfect,
  upload e propagazione cross-device sono riportati in note storiche, non ritestati qui.
  Ripetere le prove sul sistema e sul dispositivo di destinazione.

Le directory `examples/` dei crate `am-auth`, `am-applemusic` e `am-cloudsync` contengono probe
diagnostici: alcuni richiedono una sessione reale, rete o un file audio. Non sono test
autocontenuti e non devono essere eseguiti in CI come se avessero credenziali.

`testdata/` contiene vettori e asset di test; `crates/am-audio/tests/assets/` contiene
un asset audio di test. I dump generati da `AM_DUMP_*` non vanno committati.

## Documentazione, pulizia e file conservati

Le riprese del README (`docs/media`) le fa `cargo test -p am-ui --lib record_readme -- --ignored`,
con una GPU e ffmpeg. `AM_SESSION` con il percorso di un `session.json` mostra le pagine di
quell'account, solo in lettura; senza, canzoni inventate. `AM_CLIPS=02,14` ne rifà solo alcune.

Questo documento è la fonte unica per chi sviluppa. Sono stati consolidati o rimossi:

- `DEVELOPMENT.md`, `MASTER-SALVATAGGIO.md` e i file `SALVATAGGIO-*.md`;
- `docs/ARCHITECTURE.md`, `docs/BACKENDS.md`, `docs/FEASIBILITY.md`;
- `tone.wav` e `docs/ui-smoke.png`.

Restano volutamente:

- `docs/config.example.toml` (esempio completo dello schema);
- `assets/fonts/README.md` e `scripts/setup.ps1` (quest'ultimo aggiornato per non
  più proporre il servizio `wrapper` rimosso);
- `LICENSE`, `LICENSE-MIT`, `LICENSE-THIRD-PARTY.md` e le licenze dei crate;
- `docs/APPLEMUSICDECRYPT-LICENSE.txt` e la documentazione vendor di `rust-glass`;
- esempi diagnostici, test, migrazioni, testdata e `avvia.cmd`.

## Credenziali, chiavi e sicurezza

Questo documento contiene endpoint, nomi dei campi, algoritmi e riferimenti al codice,
ma **non valori** di:

- password, email/account, cookie, token JWT o `media-user-token`;
- `X-Token`, `X-Dsid`, `X-Guid`/`X-Apple-Cuid`, `X-Apple-I-MD*`, `X-Apple-AMD*` o
  `X-Apple-ActionSignature` con valori reali;
- CUID, update ID, session ID, persistent ID, GUID o identificatori privati dell'account;
- chiavi di sessione FairPlay, CKC, SAP/ADI o altre chiavi private;
- percorsi utente, catture di rete o dump contenenti dati personali.

I materiali crittografici e le tabelle del protocollo sono isolati in `am-auth`,
`am-cloudsync` e `am-fps`; i vettori di test sono separati dai dati dell'account.

**Avvertenze di sicurezza del codice attuale:** alcuni builder HTTP in `am-auth`,
`am-auth/src/provision.rs` e `am-cloudsync` usano `danger_accept_invalid_certs(true)`.
Non presentare il client come un'implementazione di produzione sicura finché questo
comportamento non è corretto e testato. I dump controllati da `AM_DUMP_*` e
`AM_DAAP_DUMP_DIR` possono contenere header, body, cookie o token: non pubblicarli.

Prima di ogni commit verificare che non siano stati aggiunti `session.json`, cookie,
token, dump o file di configurazione locale.

## Limiti, note storiche e fonti

- Le API pubbliche Apple documentano catalogo e metadati, non un SDK desktop per il PCM
  Lossless. Il percorso FairPlay locale è un'implementazione di terze parti e non è
  ufficialmente supportato da Apple.
- Le sezioni storiche su `wrapper`, Temari, il servizio di chiavi esterno e il login
  delegato sono superate: il codice attuale usa FairPlay nativo SPC v2 → CKC → `cbcs`
  e provisioning ADI nativo.
- Le note di salvataggio contenevano anche stato dell'account e identificatori locali;
  non sono state trasferite in questo README per sicurezza e perché erano note di
  processo, non documentazione stabile.
- Documentazione ufficiale: [Apple Music API](https://developer.apple.com/documentation/applemusicapi/)
  e [MusicKit](https://developer.apple.com/musickit/).
- Riferimenti storici e licenze: [AppleMusicDecrypt](https://github.com/WorldObservationLog/AppleMusicDecrypt),
  [Temari](https://github.com/WorldObservationLog/Temari),
  [Sidra](https://github.com/wimpysworld/sidra),
  [hiro](https://github.com/WorldObservationLog/hiro) e
  [kotone](https://pypi.org/project/kotone/). Sono citati per tracciare le origini,
  non per indicare il percorso corrente.

## Licenze

Il codice originale del progetto è disponibile con **MIT OR Apache-2.0**. Parti derivate:

- `am-fps`: adattamento di parti di kotone (MIT); testo in `crates/am-fps/LICENSE-kotone`.
- `am-auth`: protocolli/provisioning derivati da hiro (AGPL-3.0-only); testo in
  `crates/am-auth/LICENSE-hiro`.
- `AppleMusicDecrypt`: riferimento architetturale; testo in
  `docs/APPLEMUSICDECRYPT-LICENSE.txt`.
- `rust-glass`: licenze e documentazione in `vendor/rust-glass/`.

Prima di distribuire un binario leggere `LICENSE-THIRD-PARTY.md` e rispettare gli obblighi
delle licenze incluse. Apple Music è un marchio di Apple Inc.; questo progetto non è
affiliato ad Apple.
