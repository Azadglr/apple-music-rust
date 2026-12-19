# Sviluppo

Aggiornato: 2026-12-14. Questo file ÃƒÂ¨ il registro onesto dello stato: cosa ÃƒÂ¨ finito,
cosa ÃƒÂ¨ in corso, cosa manca, cosa ÃƒÂ¨ rotto e cosa non ÃƒÂ¨ verificabile senza un account.

> **Nota:** la parte più recente è «Aggiornamento 2026-12-14 (ottava parte): seek, RAM e Hi-Res» in fondo. Le citazioni storiche di Hiro, wrapper, del limite dei primi 15 secondi e dello stato dispositivo preconfezionato sono superate.

## Come ÃƒÂ¨ stato costruito

1. Analisi delle tre repository di riferimento (AppleMusicDecrypt, Temari, Sidra) e
   verifica delle licenze.
2. Ricerca sulle superfici ufficiali Apple e sui limiti di FairPlay.
3. Documento di fattibilitÃƒÂ  con decisione architetturale (`docs/FEASIBILITY.md`).
4. Implementazione bottom-up: dominio Ã¢â€ â€™ configurazione Ã¢â€ â€™ database Ã¢â€ â€™ backend audio Ã¢â€ â€™
   motore Ã¢â€ â€™ DSP Ã¢â€ â€™ integrazione Apple Ã¢â€ â€™ UI.
5. Test per ogni componente che si puÃƒÂ² verificare offline; clippy pulito; fmt.

## Completato e verificato

| Area | Stato | Prova |
|---|---|---|
| Tipi di dominio, tier di qualitÃƒÂ , descrittori di formato | Ã¢Å“â€¦ | `am-core` test |
| Configurazione tipizzata, validazione, round-trip TOML | Ã¢Å“â€¦ | `am-config` test |
| SQLite: libreria, cronologia, preferiti, playlist, cache | Ã¢Å“â€¦ | `am-db` test |
| Decifratura FairPlay (template, sample, coda non allineata) | Ã¢Å“â€¦ | `am-fairplay` test |
| Conversioni di formato, comprese 24-bit e sign-extension | Ã¢Å“â€¦ | `am-output` test |
| Enumerazione dispositivi e sink condiviso CPAL | Ã¢Å“â€¦ (dispositivo reale) | build + run |
| Sink WASAPI esclusivo | Ã¢Å“â€¦ compilato e usato su Windows | `cargo run` |
| Ring buffer SPSC, gain, crossfade equal-power | Ã¢Å“â€¦ | `am-audio` test |
| Pass-through a volume 1.0 senza alterare un campione | Ã¢Å“â€¦ | `engine::tests::unity_volume_path_is_sample_exact` |
| Trasporto, seek, volume, gapless a due deck | Ã¢Å“â€¦ | `tests/transport.rs` |
| Diagnostica di percorso e regole bit-perfect | Ã¢Å“â€¦ | `am-audio::diagnostics` test |
| BPM, tonalitÃƒÂ , energia, loudness, struttura | Ã¢Å“â€¦ | `am-analysis` test |
| Pianificazione transizioni e WSOLA | Ã¢Å“â€¦ | `am-automix` test |
| Parsing manifest, qualitÃƒÂ  per gruppo, selezione resa | Ã¢Å“â€¦ | `am-applemusic` test |
| Parser fMP4, `trun`, retype init, rewrite frammenti | Ã¢Å“â€¦ | `am-applemusic` test |
| Token scraping, cookie parsing, JWT expiry | Ã¢Å“â€¦ | `am-applemusic::auth` test |
| Testi TTML Ã¢â€ â€ LRC | Ã¢Å“â€¦ | `am-applemusic::lyrics` test |
| Scansione locale, tag, artwork | Ã¢Å“â€¦ | `am-local`, `am-meta` test |
| UI: navigazione, player, coda, testi, impostazioni, diagnostica | Ã¢Å“â€¦ compilata e avviata | `cargo build` |
| CI Windows + Linux (fmt, clippy, test) | Ã¢Å“â€¦ | `.github/workflows/ci.yml` |
| Percorso completo locale: import Ã¢â€ â€™ database Ã¢â€ â€™ catalogo Ã¢â€ â€™ motore Ã¢â€ â€™ riproduzione | Ã¢Å“â€¦ | `am-tests` |
| Login account: cookie, validazione, sessione su disco, schermata Account | Ã¢Å“â€¦ **provato con account reale** | `--login` ha risposto Ã‚Â«Accesso riuscito. Storefront: itÃ‚Â» |
| Sonda end-to-end: decifratura, decodifica, formato misurato, RMS | Ã¢Å“â€¦ **OK su brano reale** | `--probe 1699712644`: 98.298 frame, RMS Ã¢Ë†â€™7 dBFS, formato conservato |
| Brani della libreria cloud Apple (compresi i custom caricati dal client originale o da iTunes): aggiunta alle playlist dell’account direttamente per ID, senza corrispondenze (`i.` → `library-songs`, resto → `songs`) | ✅ | `am-catalog::add_track_to_apple_playlist`; `am-applemusic::Client::add_playlist_track` + test
| Upload di brani locali nella libreria Apple via ponte iTunes (l’API pubblica non offre upload; il client originale usa un canale privato): voce di menu «Carica nella libreria Apple…», richiede iTunes installato con iTunes Match; installazione guidata via winget dal menu | ✅ | `am-catalog::send_file_to_itunes` (COM `iTunes.Application`, attende il completamento) + `install_itunes`/`itunes_installed` (winget `Apple.iTunes`); `am-ui` menu brano locale
| Percorso bit-perfect (24-bit/48 kHz, WASAPI esclusivo) | Ã¢Å“â€¦ **verdetto del motore: bit-perfect** | `--play --exclusive` |
| Copertura dell'intero brano | Ã¢Å¡Â Ã¯Â¸Â solo col wrapper | `--probe --seconds 20` segnala la copertura parziale senza |
| Due entry `stsd` e indice `tfhd` | Ã¢Å“â€¦ | file decifrato decodificato da ffmpeg senza errori |
| Durate `mvhd`/`mdhd` derivate dalla playlist | Ã¢Å“â€¦ | ffprobe riporta 9:07 invece di 0:15 |
| Verifica indipendente del file decifrato | Ã¢Å“â€¦ | `ffprobe` alac/48000/24-bit, `ffmpeg` decodifica senza errori, mean Ã¢Ë†â€™8.3 dB |
| Resampling di percorso quando il dispositivo ha un altro rate | Ã¢Å“â€¦ | `am-audio::resample` test sinc 440 Hz |
| Ricerca catalogo con la sessione salvata | Ã¢Å“â€¦ | `--search "my eyes"` Ã¢â€ â€™ 10 brani, primo = il brano della sonda |
| Schermata Account nella UI | Ã¢Å“â€¦ compilata e avviabile | `cargo run -p am-app` |
| Motore Hiro: brano intero, 24/48 e 24/192 | Ã¢Å“â€¦ **verificato** | `--probe --engine hiro` su 566322365 e 268443097 |
| File Hiro corretto anche a fine brano | Ã¢Å“â€¦ | ffmpeg: nessun errore, ZCR 0,052 a 4:00 |
| Bit-perfect tramite Hiro | Ã¢Å“â€¦ | `--play --engine hiro --exclusive` Ã¢â€ â€™ `bit_perfect=true` |
| Slider volume progressivo (step 0.01, 140 px) e seek a rilascio | Ã¢Å“â€¦ | UI |
| Scrub della barra di avanzamento senza conflitto con gli eventi di posizione | Ã¢Å“â€¦ | UI |
| Scorciatoie: spazio, n/p, Ã¢â€ Â/Ã¢â€ â€™ Ã‚Â±5 s, +/Ã¢Ë†â€™ volume | Ã¢Å“â€¦ | UI |
| Resampler: cutoff corretto (upsampling a banda piena) | Ã¢Å“â€¦ | test sinc |
| Posizione = frame inviati al dispositivo (niente look-ahead) | Ã¢Å“â€¦ | `devcheck` 1,02Ã¢â‚¬â€œ1,05Ãƒâ€” su DAC reale |
| Pad del resampler ridotto a 1 frame | Ã¢Å“â€¦ | stessa misura |
| Elenco dispositivi coerente con la modalitÃƒÂ  (nomi per condivisa, id per esclusiva) | Ã¢Å“â€¦ | `--devices` e `--devices --exclusive` |
| Nomi leggibili dei dispositivi (property store) | Ã¢Å“â€¦ | `--devices` |
| Esclusiva con ripiego al formato di mix del dispositivo | Ã¢Å“â€¦ parziale: apre e suona, ma converte | su FiiO K11 l'esclusiva rifiuta S16/S24/S32 nativi |
| `format_matches_source` onesto (prima sempre vero) | Ã¢Å“â€¦ | `bit_perfect=false` quando converte |
| Kit di verifica fuori linea: `rendercheck` scrive l'uscita del packer in un WAV | Ã¢Å“â€¦ | confronto RMS canale per canale con la sorgente |
| Resampler a guadagno unitario verificato (Ã¢Ë†â€™24,084 dB in ingresso e in uscita) | Ã¢Å“â€¦ | tono 1 kHz, 48Ã¢â€ â€™48 e 48Ã¢â€ â€™192 |
| **Formato dei campioni decodificati** (ALAC esce a 32 bit, noi dichiaravamo 24) | Ã¢Å“â€¦ **corretto** | file 24 bit: canali e livelli identici alla sorgente |
| Apertura di file lossless senza larghezza dichiarata | Ã¢Å“â€¦ | ALAC/FLAC Ã¢â€ â€™ S24, canali sconosciuti Ã¢â€ â€™ stereo |
| Badge di qualitÃƒÂ  nei risultati di ricerca (misurata dal manifest) | Ã¢Å“â€¦ | `--scan` usa la stessa sonda |
| Hi-Res 24-bit/192 kHz: decifratura, decodifica, bit-perfect | Ã¢Å“â€¦ **provato** (primo frammento) | `--probe` e `--play --exclusive` su id 268443097 |
| Brani custom del cloud Apple (upload senza gemello di catalogo, MP3/AIFF) riprodotti: `Codec::Mp3` + PCM big-endian nel decodatore, asset di libreria via webPlayback | ✅ | fixture MP3 decodificata in test (`am-audio::source::an_upload_mp3_decodes_as_a_stream`) |
| Brani locali aggiungibili alle playlist dell’account: match con la copia in libreria Apple (nome, artista, durata ±3 s) e aggiunta della copia (`library_song_search`) | ✅ | `am-catalog::match_library_song` (2 test); l’upload di nuovi file non ha API pubblica |

| Riordino di una playlist trascinando le canzoni, con autoscroll ai bordi: locali e dell’account (ordine salvato sui server Apple con la stessa chiamata `PUT` del player web, `am-applemusic::playlist_edit::reorder_playlist`) | ✅ | `am-ui::track_drag` (6 test) + test GPU end-to-end; `am-db::move_playlist_item`; test HTTP del `PUT` di riordino |

- **Upload della libreria ai server Apple (Genius Fiber / UCGovernor), crate `am-cloudsync`.**
  Reverse engineering di AMPLibraryAgent.exe per la prima metà del protocollo,
  validato live: il crate parla con `genius-3.itunes.apple.com` e riceve risposte
  di protocollo da `requestLibraryUpdate` (stati osservati 4100 -> 4002 -> 4007).
  Chiavi esatte del body estratte dal binario (`cuid`, `itunes-version`
  "1.7.3.57", `itunes-platform" "Windows", `itunes-match-protocol-version` 16,
  `troveid`, `num-tracks`, ...); bag versionato `ix=6` parsato (654 chiavi);
  header anisette e SAP riusati da `am-auth` cosi come sono (nessun componente
  Windows-only: portabilita Linux preservata). Mancano: il CUID/TID assegnato
  dal server (dizionario `cloud-info`), il work loop di upload (stati 10-0x14),
  la fase fingerprint/SIM. Registro dettagliato in `re-am/findings-upload.md`
  (scratch Vibe).

## In corso

- **Test su altri brani e generi.** La verifica ÃƒÂ¨ stata fatta su un brano ALAC 24-bit/48
  kHz; mancano tracce Hi-Res vere (88.2/96/176.4/192 kHz) per il percorso sopra i
  48 kHz, che ÃƒÂ¨ la parte piÃƒÂ¹ delicata del progetto.
- **Wrapper.** La verifica ha usato il contesto preshare incorporato, che ha funzionato
  su questo brano. Va provato anche un wrapper reale per capire quando serve davvero.

## Mancante

| FunzionalitÃƒÂ  | Nota |
|---|---|
| Import cartella con dialogo di sistema | serve `rfd` o shell nativa |
| Download offline persistente | oggi il file decifrato ÃƒÂ¨ temporaneo |
| MPRIS / SMTC | esiste il trait `MediaControls`, nessun backend |
| Decodifica Atmos Ã¢â€ â€™ multicanale | ora si riproduce come E-AC-3 stereo |
| Gestione errori device con retry automatico | oggi solo segnalazione |
| Riproduzione dalla coda Apple con automix reale | il piano esiste, il rendering del time-stretch nel motore no |
| Impostazioni per lingua/testi | fissate in configurazione |
| Wrapper reale | nessuno disponibile: finora basta il preshare |

## Problemi noti

1. **Senza `wrapper` solo i primi ~15 s sono corretti.** Accertato: il primo frammento
   usa la chiave preshare (decodifica pulita, ZCR 0,009), dal secondo Apple passa a una
   chiave per traccia e il decoder rifiuta i frame (`Invalid data found`). Il contesto
   preshare ÃƒÂ¨ quindi un ripiego, non una soluzione. Vedi `docs/WRAPPER.md`.
   Attenzione: la sonda misura RMS e picco, non confronta con un riferimento, quindi
   Ã‚Â«OKÃ‚Â» da solo non prova la correttezza Ã¢â‚¬â€ ora perÃƒÂ² segnala la copertura parziale.
2. **`rfd_like_pick` restituisce sempre `None`.** Il pulsante "Importa cartella" non
   apre nulla finchÃƒÂ© non si collega un dialog.
3. **Il replay del buffer di seek.** Dopo un seek il decoder svuota il ring, quindi si
   sente un breve stacco: non ÃƒÂ¨ gapless attorno ai seek.
4. **`position_ms` include il buffer.** ÃƒË† la posizione *letta*, non *udita*; la UI
   compensa solo visivamente.
5. **Volume in modalitÃƒÂ  Pure.** Con volume Ã¢â€°Â  1.0 il percorso non ÃƒÂ¨ piÃƒÂ¹ bit-perfect:
   viene segnalato, non impedito.
6. **Cambio formato fra due tracce.** Il sink viene riaperto, quindi la transizione non ÃƒÂ¨
   senza interruzioni se il formato cambia.
7. **Nessuna verifica automatica del plaintext.** Mancano vettori campione noti nel
   repository per confrontare i byte decifrati.
8. **Negoziazione del periodo WASAPI euristica.** Su questo endpoint l'inizializzazione
   esclusiva riesce solo con buffer pari al periodo minimo; la ricerca prova alcune
   combinazioni documentate e poi degrada a condiviso. Su altri DAC puÃƒÂ² servire una
   sequenza diversa.
9. **Primo callback in underrun.** Il sink viene aperto prima che il decoder abbia
   riempito il ring: i primi ~3 ms sono silenzio.

## Limitazioni Apple Music

- Il lossless non ÃƒÂ¨ un'API ufficiale: il percorso puÃƒÂ² rompersi se Apple cambia manifest
  o contesto FairPlay. Tutto l'accesso passa da punti isolati.
- Il developer token ÃƒÂ¨ privilegiato ma non nostro: puÃƒÂ² cambiare forma o essere revocato.
- I testi sincronizzati richiedono l'endpoint web (`amp-api`).
- La disponibilitÃƒÂ  delle rese dipende da storefront, licenza e account.
- Alcune tracce non hanno alcuna resa lossless: l'app lo mostra, non simula.

## CompatibilitÃƒÂ 

| Piattaforma | Stato |
|---|---|
| Windows 10/11 x64 | build e test verdi; WASAPI esclusivo compilato |
| Windows ARM64 | non testato |
| Linux x86_64 | codice scritto, CI compila; ALSA non testato su hardware reale |
| Linux ARM64 | non testato |
| macOS | compila (sink condiviso), fuori dall'ambito richiesto |

## Prossimi obiettivi

1. Verifica end-to-end con account reale; correggere quel che ne emerge.
2. Diagnostica PCM (RMS, DC, clipping, confronto con vettori noti).
3. Dialog di importazione e MPRIS/SMTC.
4. Rendering del time-stretch dentro il motore per l'automix reale.
5. Cache su disco dei brani decifrati con scadenza.
6. Test di integrazione con manifest registrati, senza rete.

## Regole di lavoro

- Nessuna funzionalitÃƒÂ  dichiarata senza un test o una build che la copra.
- Nessun dato finto presentato come dato Apple.
- Ogni scorciatoia documentata qui sopra, non nascosta.
## Aggiornamento 2026-12-14 (seconda parte)

Fatto in questo giro:

- Ricerca: `description` delle playlist puo essere testo o `{short, standard}`; prima un risultato con l'oggetto faceva fallire l'intera ricerca.
- Console: la build release usa `windows_subsystem = "windows"`, niente finestra nera; la CLI riaggancia il terminale del genitore quando ci sono argomenti.
- Seek: svuota subito il ring e sposta il cursore, poi il decoder salta. La barra si aggiorna all'istante invece di continuare dal punto vecchio.
- Modalita debug (Impostazioni -> Audio): formato reale della sorgente e dell'uscita, frequenza, profondita, underrun, frame inviati, volume. Sta anche nella schermata di riproduzione e nella CLI (`--play-file`).
- Nuovo test di integrazione che guida il ciclo della UI (`crates/am-tests/tests/ui_playback.rs`).

Ancora aperto, in quest'ordine:

1. FairPlay in Rust, per sostituire `python -m hiro`: serve il builder SPC v2, il parse del CKC e la derivazione del contesto (tabelle, stato, registri). Fin li non si tocca l'architettura: basta una terza implementazione di `KeySource`.
2. Provisioning ADI nativo: oggi lo stato `grandslam.json` (profilo Windows 208 byte) e la sessione Store di ripiego vengono da Hiro. Il resto del login e nativo.
3. Volume: riverificare la latenza dopo il seek immediato; se resta, spostare lo scaling dentro il sink invece che nel mixer.

## Aggiornamento 2026-12-14 (terza parte): login con password

Fatto e verificato: il login with password arriva al token e l'app dice «Credenziali valide. Storefront: it».

- `am-auth`: anisette in Rust per i profili store (272), windows (208) e android (384), OTP verificato byte per byte col riferimento; SRP-6a di GrandSlam con PBKDF2 e codifiche minime (vettore di prova in `srp.rs`), 2FA con decifratura dello `spd` (AES-256-CBC, HMAC delle etichette), invio del codice su `validateCode`, login Store con `attempt/why/signIn` e firma SAP, `createMusicToken` per il `media-user-token`.
- Intestazioni anisette: fingerprint del client per profilo, `X-Apple-Store-Front` dal bag JSON (`bag.xml?ix=6&format=json&locale=it-IT`, con suffisso), e per il canale Store solo AMD/AMD-M del profilo Store.
- Intestazioni e corpo sono allineati al client di riferimento; il pacchetto SAP e la firma sono verificati con vettori fissi.

Limiti noti di questo giro:

- Il login Store con password su `/auth/v1/native` risponde 200 con corpo vuoto (anche al riferimento): il `passwordToken` buono e quello dalla sessione Store di ripiego in `hiro/store.json`, non da un `login Store` nuovo. Da togliere quando si capisce il canale giusto.
- Il provisioning ADI (generare `grandslam.json` senza Hiro) manca ancora.
- Il codice di verifica 2FA viene chiesto in terminale; risulta la sessione gia verificata dal telefono.
- Trace di debug (`AM_DEBUG_AUTH`, `login-debug.cmd`) da rimuovere prima di una release: scrivono richieste e risposte su disco; la password e offuscata.


## Aggiornamento 2026-12-14 (quarta parte): FairPlay nativo, streaming, niente Python

Stato attuale (prevale sulle sezioni storiche che citano Hiro, wrapper o il limite dei primi 15 s):

- `am-fps` (nuovo): port Rust di kotone. SPC v2 (TLLV, ExtDeviceAuth, `D(R2)`/SessionKeyR1, movieId, contenitore RSA-OAEP-SHA256 + AES-CBC), parse/unwrap CKC, decifratura `cbcs` AES-128-CBC con sottocampioni. Vettori: `dfunc`, ExtDeviceAuth, TLLV completo byte per byte, movieId, wrap key, AES NIST.
- `am-auth`: SAP parametrico Windows/Android, login Store veloce con PET (`/auth/v1/native/fast`), client FPS nativo (SPC → POST firmato SAP → CKC → chiave+IV), `StoreSession` salvata in `session.json`, sessione Store salvata come fallback.
- `am-applemusic`: `FpsKeySource` (nessun wrapper, nessun contesto preshare), decifratura `cbcs` con `senc`/`tenc`, streaming a frammenti con canale limitato e `FormatReader` non seekable; `seek` riapre il flusso dal segmento che contiene il punto. Niente file temporaneo del brano intero.
- Rimossi: motore Hiro, `am-fairplay` (Temari), contesto preshare incorporato, selettore motore, URL wrapper, istruzioni Hiro. Una configurazione vecchia con `engine`, `key_source` o `wrapper_url` viene caricata ignorando quelle chiavi.
- Stato dispositivo: `auth_device.json`, `store_device.json`, `fps_cert.der`, `identity.json` nella directory dati. La sessione Store è stata migrata in `session.json`.

Verifica eseguita:

- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check`.
- `--probe 1488408568 --seconds 20`: ALAC 44100/24, 884736 frame, RMS -12.1 dBFS, picco -1.0 dBFS, formato conservato; due segmenti con rotazione della chiave (preshare → chiave per traccia).
- `--probe 1488408568 --seconds 3` e test di seek streaming: OK.
- Endpoint fast Store raggiunto con credenziali finte: risposta plist valida (nessun errore di firma SAP/header).

Limiti noti di questo giro:

- Il provisioning ADI di un nuovo dispositivo non è ancora nativo: servono file di stato già provisionati. Login e FPS non dipendono più da Python, ma la creazione di `auth_device.json`/`store_device.json` da zero resta da portare.
- Il login fast con PET non è stato provato end-to-end con l'account reale in questo giro: il test con credenziali finte verifica headers/SAP; in mancanza, il flusso usa la sessione Store salvata. Una prova con `--login-password` reale è il primo controllo da fare.
- La sessione con solo cookie consente il catalogo ma non la riproduzione (serve la sessione Store). La UI ora mostra solo l'accesso con password.

## Aggiornamento 2026-12-14 (quinta parte): login dalla UI verificato da zero

- Verifica reale fatta con `session.json` rimosso: login dalla UI con email e password, account connesso, storefront `it`, sessione Store salvata. Nessun avviso in interfaccia; `--whoami` e `--probe 1488408568 --seconds 3` riusciti (ALAC 44100/24, formato conservato, FairPlay nativo).
- Il canale Store classico Android (`POST /auth/v1/native` con SAP Android e cookie jar dedicato) ora funziona ed è il percorso principale del login. La sessione che produce usa il GUID dello store device e il percorso FPS già verificato.
- Il fast Store Windows (`/auth/v1/native/fast` con PET) supera il login Store ma `createMusicToken` per quella sessione restituisce `{"music_token":null}`. Resta come fallback secondario: non blocca il login normale e va completato lato Windows solo se il canale classico dovesse fallire per qualche account.
- Il 2FA non è stato richiesto in una delle prove perché il dispositivo era già considerato fidato; il percorso codice/2FA resta attivo.
- Lo storefront di catalogo viene ricavato dallo header Store (`143450-2,31` → `it`) subito dopo il login; l'`AppleClient` viene ricreato se l'account appartiene a uno storefront diverso da quello configurato, quindi un altro Apple ID non richiede di impostare a mano il paese prima del primo accesso.

## Build portabile di test (device seed) — storico

La feature `bundled-device-state` e la cartella `seed/` sono state rimosse dopo
l'implementazione del provisioning ADI nativo. Le build v1/v2 già prodotte restano
artefatti privati obsoleti e non vanno più usate per collaudare un PC nuovo.

## Aggiornamento 2026-12-14 (sesta parte): login Store via PET Android

- Prova su un altro PC con un altro Apple ID: SRP/2FA GrandSlam riusciti, ma il login Store classico ha risposto `Check the account information you entered and try again` e il fast Windows ha restituito `{"music_token":null}`. Il problema non era il dispositivo incorporato ma il canale Store usato per gli account con 2FA.
- Aggiunto il percorso Store Android con PET (`/auth/v1/native`, `credentialSource=5`, `X-DSID`, firma SAP Android): è il flusso del riferimento `deprecated/pet_login.py`. Ordine di login: classico → PET Android → fast Windows → sessione salvata come ultimo ripiego.
- La richiesta del bag usa lo User-Agent Android del profilo store: senza, Apple restituisce il bag Windows (`/auth/v1/native/fast`) e il suffisso musicale manca. Se lo Store risponde `SetUserAndReset` con un altro `x-set-apple-store-front`, il login ritenta una volta con quello storefront.
- Gli errori Store ora riportano `failureType`, `errorCode`, `action` e `status`, oltre al messaggio Apple.
- Verifica reale: con la build portabile v2 (stesso seed dispositivo, altro PC e altro Apple ID) il login dalla UI è riuscito. La v2 include il nuovo canale Store Android via PET oltre a classico e fast; senza il log del PC di test non è registrato quale dei tre canali abbia effettivamente risposto.

## Aggiornamento 2026-12-14 (settima parte): provisioning ADI nativo

Lo stato dispositivo non è più un prerequisito: al primo accesso l'app lo crea da sé,
in Rust, senza Hiro, Python o seed.

Implementato:

- `am-auth::adi_provisioning`: parser delle tabelle request/end, decodifica delle
  matrici e delle chiavi di risposta (con verifica dello schedule AES-128), chiave e
  payload PTM autenticati, digest hardware e sessione Store/GrandSlam. Le tabelle e gli
  algoritmi di adjust sono un port generato da Hiro; i vettori di parità stanno in
  `testdata/adi_provisioning_vector.json`.
- `am-auth::identity`: identità Store generata per installazione (`android_id` casuale,
  GUID a 111 caratteri, store GUID a 12 caratteri, device id, user-agent/client-info
  Android). Il primo segmento del GUID usa un digest strutturale del progetto, non il
  digest del device-key-engine: i client KBSync/SBSync non fanno parte di questa app.
- `am-auth::provision`: client HTTPS dedicato (GSA lookup, bag Store, start/finish),
  costruzione dei profili Windows (208 byte) e Store (272 byte), scrittura di
  `auth_device.json`, `store_device.json` e `identity.json`; `ensure_device_state`
  provisiona solo i file mancanti e non li sovrascrive.
- UI e CLI chiamano il provisioning prima di `SignIn`; `FpsKeySource` carica i profili
  quando servono, quindi l'app si avvia anche su una cartella dati vuota.
- Rimossi la feature `bundled-device-state`, `seed.rs` e le istruzioni relative al seed.

Verifica eseguita:

- `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo fmt --all --check`.
- Provisioning live da directory vuota: profili Windows e Store creati e parsabili,
  stato Store (272) e GrandSlam (208) coerenti; `identity.json` generato.
- Vettore fisso per `android_id=0123456789abcdef`: F2, F4, device id, store GUID,
  hardware hash e user-agent coincidono con le formule di Hiro; F1 resta il digest
  strutturale del progetto ed è coperto dal test.
- Test offline di integrazione provisioning → OTP: lo stato GrandSlam/Store prodotto
  dalla sessione di provisioning alimenta `adi::otp_header` (versione 5 con platform 2
  per Windows, versione 4 per Store) e `adi::machine_header`; challenge e PTM manomessi
  vengono rifiutati.
- Con il profilo Windows nativo una richiesta GSA con credenziali finte arriva al
  controllo account (`ec=-20970`), non a un rifiuto del dispositivo; con il profilo
  Store nativo il login classico con credenziali finte risponde `errorCode=-20101`
  (credenziali), non un errore di dispositivo.
- Test del binario in un profilo Windows pulito e isolato (cartelle
  `USERPROFILE`/`APPDATA`/`LOCALAPPDATA` temporanee): `--login-password` con
  credenziali finte ha stampato `Dispositivo ADI preparato (Windows=true, Store=true)`,
  creato `auth_device.json`, `store_device.json` e `identity.json`, e poi si è fermato
  solo sul rifiuto credenziali di GSA.
- Confronto con la vecchia build v2: la v2 contiene tutti i 18 campi del profilo
  dispositivo (GUID, device id, hash locali e stato ADI); la build nativa non contiene
  nessuno dei campi identificativi, solo stringhe generiche condivise (`extra_data`
  a zeri e lo user-agent Android di default).
- `--probe 1488408568 --seconds 3` con la nuova build e i profili esistenti: ALAC
  44100/24, FairPlay nativo, esito OK.
- Avvio della UI dopo il reset completo di sessione e profili (cartella dati con solo
  configurazione/libreria): finestra `Apple Music Rust` aperta e chiusa normalmente,
  nessun file dispositivo creato all'avvio. Conferma che il caricamento differito dei
  profili in `FpsKeySource` non blocca più il primo avvio.
- Prova UI reale dopo il reset: al primo invio del login il log dell'app ha registrato
  `profili ADI preparati windows=true store=true`; sono comparsi `auth_device.json`,
  `store_device.json` e `identity.json` e, a login concluso, `session.json`.
- Verifica della sessione appena creata: `--whoami` risponde credenziali valide,
  storefront `it`; la sessione Store contiene lo stesso GUID del nuovo
  `store_device.json`, coerente con `identity.json`, con storefront Store
  `143450-2,31`; `--probe 1488408568 --seconds 3` dà ALAC 44100/24, FairPlay nativo e
  esito OK. Il collaudo con un account reale da cartella dati vuota è quindi riuscito.

Note:

- ogni installazione nuova su un PC può occupare un ulteriore slot dispositivo
  dell'account;
- i moduli `am-auth` derivano da Hiro (AGPL-3.0-only): vedi
  `LICENSE-THIRD-PARTY.md` e `crates/am-auth/LICENSE-hiro` prima di distribuire un
  binario.

## Aggiornamento 2026-12-14 (ottava parte): seek, RAM e Hi-Res

Sintomi segnalati: il seek diventava via via più lento fino a decine di secondi, la RAM
saliva durante l'ascolto, e i brani Hi-Res mostravano `alac 1 Hz/24 bit` e non
partivano.

Cause e correzioni:

- **Resampler**: nel percorso condiviso il bridge 44.1→192 kHz chiedeva
  `frames * ratio + 32` frame sorgente a ogni callback. Il padding di 32 frame veniva
  aggiunto **ogni volta**, quindi la cronologia del resampler cresceva di 32 frame per
  callback; il seek non la azzerava e l'audio nuovo restava accodato dietro secondi di
  audio già letto. Inoltre questo spiega il crescere della RAM. Ora `Resampler` ha un
  input scheduler con credito frazionario e un look-ahead iniziale fisso (64 frame):
  richiede in media esattamente `output * ratio` frame, e la cronologia resta limitata.
  Il bridge viene ricostruito se cambia il sample rate della sorgente o dell'uscita.
- **Hi-Res**: per l'ALAC 24/192 Apple mette `1` nel campo sample-rate dello sample
  entry (il rate reale 192000 sta nel cookie ALAC e nel timescale di `mdhd`). Symphonia
  riportava quindi 1 Hz, l'engine apriva un sink a 1 Hz e il resampler produceva una
  cronologia enormemente crescente. `FileTrackSource` ora usa l'hint del manifest
  (codec corrispondente) quando il rate del container è implausibile, e lo propaga
  anche al decoder e alla durata calcolata.
- **Streaming**: ogni worker ora ha un abort handle (viene fermato a seek e alla
  chiusura); la coda tiene un solo segmento in attesa invece di tre; il `Vec` del
  segmento consumato viene rilasciato; la decifratura FairPlay gira su
  `spawn_blocking` invece di occupare i due worker Tokio dell'app.

Verifica eseguita:

- `cargo test --workspace`, clippy e fmt verdi.
- Test resampler: cronologia limitata su 44.1→48, 192→48, 8→48 e 48→44.1 kHz, con
  dimensioni di callback variabili; il vecchio padding faceva crescere la cronologia
  oltre 4096 frame sorgente.
- Test engine: `bridge_history_stays_bounded_during_playback` (400 callback 44.1→192
  kHz), `bridge_rebuilds_when_the_source_rate_changes`,
  `implausible_container_rate_falls_back_to_the_matching_hint`.
- `--probe 268443097 --seconds 5`: `alac 192000 Hz/24 bit → alac 192000 Hz`,
  formato conservato, FairPlay nativo, esito OK.
- `--probe 1488408568 --seconds 5`: ALAC 44100/24, FairPlay nativo, esito OK.
- Prova del motore reale con uscita mutata (volume 0) sul dispositivo predefinito
  (sink condiviso 192 kHz): sorgente 44.1→192, `underrun=0` durante la riproduzione
  stabile, memoria stabile; Hi-Res ora riporta sorgente 192 kHz.
- Prova di seek ripetuti sul sorgente: tempi tipicamente sotto il secondo, con picchi
  intorno a 1,8 s in debug su Hi-Res, e memoria che non cresce più.

Limite noto: un seek lontano deve ancora scaricare e decifrare il segmento HLS che
contiene il punto (i segmenti Apple durano circa 7-15 s). Il collo di bottiglia è la
rete, non più la coda del resampler; per ridurlo ancora servirebbe un seek a livello di
campione dentro il singolo `moof`/`mdat`.

## Aggiornamento 2026-12-15 (nona parte): cache in RAM e percorso audio in tempo reale

Richiesta principale: una modalita "connessione lenta" che tenga in RAM i segmenti del
brano corrente, cosi tornando indietro non vengono riscaricati. Doveva essere spenta di
default per non cambiare il comportamento normale. Nella stessa segnalazione sono stati
descritti piccoli rumori all'inizio di alcuni segmenti e a ogni seek.

### Cache dei segmenti

- Nuovo campo `cache_track_in_ram` in `[apple_music]`, `false` di default. I file di
  configurazione esistenti senza il campo continuano a caricare con il valore spento.
- `RamCachePolicy` e la cache privata `SegmentCache` sono in `am-applemusic::stream`.
  Ogni `StreamPlan` registra la propria cache nella policy condivisa; il worker la
  consulta **prima** di download, richiesta della chiave e decifratura. Dopo una
  decifratura riuscita il segmento chiaro viene inserito nella cache.
- La cache vive nel `StreamPlan`, quindi sopravvive alle riaperture del seek. I byte
  sono `Arc<Vec<u8>>`: il worker, il canale e il segmento in riproduzione condividono
  la stessa allocazione, senza copie. Il `MediaStream` rilascia il proprio `Arc` appena
  il segmento e' stato consumato.
- La policy e' condivisa con `Services.ram_cache`; il toggle in Impostazioni aggiorna
  subito policy e configurazione, senza riaprire il brano. Spegnendola, tutte le cache
  registrate vengono svuotate; accendendola, vale dai segmenti successivi.
- Nuova scheda **Connessione -> Modalita connessione lenta**, con avviso sull'uso di
  memoria (soprattutto Hi-Res) e nota sul salvataggio esplicito.
- `docs/config.example.toml` e' stato aggiornato (e ripulito dei vecchi campi wrapper).

Verifica della cache su un brano Apple reale: dopo aver letto i primi 16 secondi con la
modalita attiva, un seek indietro a 2 secondi e' stato servito dalla cache (log dei
segmenti 0 e 1) in circa 5,4 ms per il primo blocco di 4096 frame. I test unitari
coprono cache hit senza rete, cache ignorata a modalita spenta e attivazione a caldo.

### Rumori su segmenti e seek

Analisi:

- il callback audio condiviso allocava sul heap a ogni callback (`let mut scratch =
  vec![...]` in `am-output::shared`), e il bridge `MixerPacker` allocava nuovamente
  `scratch` e `converted` a ogni callback;
- `Resampler::produce` creava un `Vec` per **ogni campione di ogni canale** per
  convertire il float nel formato sorgente; anche i contatori di `AM_DEBUG_FILL`
  facevano lookup di variabili d'ambiente dentro il callback;
- il percorso esclusivo WASAPI allocava un `Vec` per campione nelle conversioni;
- il seek svuotava il ring e riattaccava il nuovo audio senza dissolvenza.

Correzioni:

- `fmt::encode_f32` scrive in un buffer a stack da 8 byte; resampler, gain, decoder e
  conversioni WASAPI non allocano piu' per campione.
- `MixerPacker` riusa i buffer del bridge; il sink condiviso riusa lo scratch del
  callback; `Resampler` prealloca la cronologia. Rimossi i controlli `AM_DEBUG_FILL`
  dal percorso audio e il controllo d'ambiente per ogni fill.
- Il writer ALSA esclusivo riusa lo stesso buffer di 1024 frame invece di allocarlo
  a ogni scrittura.
- Aggiunto `tests/realtime_alloc.rs`: dopo il warm-up, 2000 fill del bridge
  44.1 kHz -> 192 kHz producono **zero allocazioni** sul heap.
- Aggiunto un confronto campione per campione tra resampling a blocchi e in un'unica
  passata: differenza massima 4,5e-7 (qualche ULP su ampiezza 0,5) e nessun passo oltre
  7,5e-3, cioe' il valore atteso della sinusoide di prova.
- Seek: dissolvenza lineare di 8 ms in uscita prima di svuotare il ring, attesa con
  timeout legato alla durata del buffer del sink, quindi dissolvenza in ingresso solo
  quando arriva audio nuovo. Test dedicato `seek_fade_mutes_then_ramps_the_new_audio`.

Verifica:

- 65 secondi di riproduzione reale mutata (volume 0) sul dispositivo condiviso 192 kHz,
  sia per ALAC 44.1/24 sia per Hi-Res 192/24, attraversando piu' confini di segmento:
  `underrun=0`, ring stabile a 131072 byte.
- Confronto PCM decodificato intorno al confine del primo segmento: nessuna
  discontinuita o campione anomalo.
- `cargo test --workspace`, clippy e fmt verdi (dopo le modifiche finali).

Limiti noti:

- la cache e' solo in RAM, per il brano corrente, senza tetto di memoria: l'avviso
  nell'interfaccia e' esplicito;
- con la modalita spenta il comportamento e la memoria restano quelli di prima
  (canale da un segmento, cronologia del resampler limitata).
- La build Linux non era stata eseguita su questa macchina (non c'e' WSL/Docker);
  la verifica e' stata fatta il 2026-12-15, vedi la decima parte.

## Aggiornamento 2026-12-15 (decima parte): build Linux verificata

Ambiente: Fedora 45 (KDE Plasma, Wayland), Rust stabile 1.100.1, ALSA + PipeWire.

Correzioni necessarie per compilare e avviare su Linux:

- `am-output/src/alsa_hw.rs` non compilava con `alsa` 0.9: `Format::S24LE3` non
  esiste (ora `S243LE`, 24 bit impacchettati), `is_running` aveva il receiver
  sbagliato, `alsa::card::Iter::new()` restituisce gia' l'iteratore,
  `PCM::hw_free` e `PollDescriptors::default` non esistono nella crate.
  `probe_formats` ora apre un handle per candidato, perche' la crate non espone
  `snd_pcm_hw_free`.
- La chiave dei dispositivi esclusivi era `hw:CARD=<nome>`; `snd_card_get_name`
  restituisce il nome descrittivo (che puo' contenere spazi), non l'id ALSA.
  Ora la chiave e' `hw:<indice>`.
- README: percorso di configurazione Linux corretto in
  `~/.config/applemusicrust/config.toml`.

Verifica eseguita:

- `cargo build --release -p am-app`: binario ELF x86-64 in
  `target/release/apple-music-rust`, librerie condivise risolte.
- `cargo test --workspace`: tutti i test verdi, nessun fallimento.
- `cargo fmt --all --check`: pulito.
- Avvio GUI su Wayland: finestra creata e processo vivo fino al timeout.
- `--devices --exclusive`: cinque card ALSA elencate con chiavi `hw:0`..`hw:4`.
- `--play-file` in condiviso: il motore avanza a circa 1,0x, zero underrun.
- `--play-file` in esclusivo su `hw:0` con un WAV 32-bit/48 kHz: sink
  S32/48 kHz, verdetto `bit_perfect=true`. Il WAV 16-bit viene rifiutato perche'
  quella card accetta solo S32_LE.

Limiti Linux noti:

- l'esclusiva non ripiega sul formato della card quando il dispositivo non
  accetta il formato sorgente: l'apertura fallisce e il motore prova il
  condiviso con la stessa chiave `hw:N`, che il backend condiviso non trova.
  Servono il ripiego di formato e una chiave valida per il condiviso.
- Con PipeWire il dispositivo puo' essere occupato (per esempio il FiiO K11):
  l'esclusiva fallisce con `Device or resource busy`.
- I formati elencati dal backend condiviso sono quelli del plugin ALSA/CPAL
  (`default`, `pipewire`), non le capacita' della card.

## Aggiornamento 2026-12-15 (undicesima parte): RAM su Linux e sample rate reale

### Memoria su Linux

- Causa all'epoca, con l'interfaccia Iced: glibc creava un'arena per ciascun worker
  del suo runtime Tokio (sedici thread) e, superata la soglia dinamica di mmap,
  non restituiva al sistema i buffer
  da piu' megabyte dei segmenti Hi-Res. Dopo pochi brani l'RSS del processo arrivava
  a ~190 MB; un'istanza appena avviata stava a ~44 MB.
- Correzione: `tune_allocator()` in `am-app` (solo Linux/glibc) chiama `mallopt`
  prima di creare i runtime: `M_ARENA_MAX=2`, `M_MMAP_THRESHOLD=128 KiB`,
  `M_TRIM_THRESHOLD=128 KiB`. Su Windows non cambia nulla.
- Misura con `--play 268443097 --seconds 45` (ALAC 24/192): prima RSS da 92 MB a
  112 MB durante la riproduzione; dopo 48 MB stabili. GUI appena avviata: ~44 MB
  RSS, ~8 MB anonimi.

### 48 kHz sul FiiO con EasyEffects/PipeWire

- L'app seleziona il brano ALAC 24/192 e chiede 192000 Hz al sink condiviso; nel
  log: `sorgente alac 192000 Hz/24 bit | uscita S24 192000 Hz | bit_perfect=false`.
- Il FiiO restava a 48 kHz perche' il grafo PipeWire stava a 48 kHz: GPU Screen
  Recorder catturava in continuo il monitor del FiiO con un nodo a 48 kHz
  (`node.rate=1/48000`). Verificato sul sistema: con `clock.force-rate=192000` il
  FiiO passa a 192 kHz anche con GSR e EasyEffects attivi; riportando il valore a 0
  torna a 48 kHz. `force-rate` e' un'impostazione di runtime; per renderla
  persistente si limita `default.clock.allowed-rates` a `[ 192000 ]` con
  `default.clock.rate = 192000` (verificato: dopo il reset di `force-rate` il grafo
  resta a 192000). In alternativa si libera la cattura a 48 kHz.
- EasyEffects applica un equalizzatore: modifica i campioni, quindi non puo' essere
  bit-perfect per definizione. L'app lo segnala correttamente (`bit_perfect=false`).
- L'esclusiva ALSA e' stata verificata a 192 kHz su una card libera con un WAV
  S32/192 (`bit_perfect=true`); sul FiiO l'apertura fallisce con
  `Device or resource busy` finche' PipeWire lo tiene aperto (GSR/registrazioni).
- Uscita pratica: con EasyEffects, per avere 192 kHz fino al DAC serve il grafo a
  192 kHz (forzato a runtime o liberando la cattura a 48 kHz); per il bit-perfect
  serve l'esclusiva senza EasyEffects.
