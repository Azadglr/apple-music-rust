# Sviluppo

Aggiornato: 2026-12-14. Questo file è il registro onesto dello stato: cosa è finito,
cosa è in corso, cosa manca, cosa è rotto e cosa non è verificabile senza un account.

## Come è stato costruito

1. Analisi delle tre repository di riferimento (AppleMusicDecrypt, Temari, Sidra) e
   verifica delle licenze.
2. Ricerca sulle superfici ufficiali Apple e sui limiti di FairPlay.
3. Documento di fattibilità con decisione architetturale (`docs/FEASIBILITY.md`).
4. Implementazione bottom-up: dominio → configurazione → database → backend audio →
   motore → DSP → integrazione Apple → UI.
5. Test per ogni componente che si può verificare offline; clippy pulito; fmt.

## Completato e verificato

| Area | Stato | Prova |
|---|---|---|
| Tipi di dominio, tier di qualità, descrittori di formato | ✅ | `am-core` test |
| Configurazione tipizzata, validazione, round-trip TOML | ✅ | `am-config` test |
| SQLite: libreria, cronologia, preferiti, playlist, cache | ✅ | `am-db` test |
| Decifratura FairPlay (template, sample, coda non allineata) | ✅ | `am-fairplay` test |
| Conversioni di formato, comprese 24-bit e sign-extension | ✅ | `am-output` test |
| Enumerazione dispositivi e sink condiviso CPAL | ✅ (dispositivo reale) | build + run |
| Sink WASAPI esclusivo | ✅ compilato e usato su Windows | `cargo run` |
| Ring buffer SPSC, gain, crossfade equal-power | ✅ | `am-audio` test |
| Pass-through a volume 1.0 senza alterare un campione | ✅ | `engine::tests::unity_volume_path_is_sample_exact` |
| Trasporto, seek, volume, gapless a due deck | ✅ | `tests/transport.rs` |
| Diagnostica di percorso e regole bit-perfect | ✅ | `am-audio::diagnostics` test |
| BPM, tonalità, energia, loudness, struttura | ✅ | `am-analysis` test |
| Pianificazione transizioni e WSOLA | ✅ | `am-automix` test |
| Parsing manifest, qualità per gruppo, selezione resa | ✅ | `am-applemusic` test |
| Parser fMP4, `trun`, retype init, rewrite frammenti | ✅ | `am-applemusic` test |
| Token scraping, cookie parsing, JWT expiry | ✅ | `am-applemusic::auth` test |
| Testi TTML ↔ LRC | ✅ | `am-applemusic::lyrics` test |
| Scansione locale, tag, artwork | ✅ | `am-local`, `am-meta` test |
| UI: navigazione, player, coda, testi, impostazioni, diagnostica | ✅ compilata e avviata | `cargo build` |
| CI Windows + Linux (fmt, clippy, test) | ✅ | `.github/workflows/ci.yml` |
| Percorso completo locale: import → database → catalogo → motore → riproduzione | ✅ | `am-tests` |
| Login account: cookie, validazione, sessione su disco, schermata Account | ✅ **provato con account reale** | `--login` ha risposto «Accesso riuscito. Storefront: it» |
| Sonda end-to-end: decifratura, decodifica, formato misurato, RMS | ✅ **OK su brano reale** | `--probe 1699712644`: 98.298 frame, RMS −7 dBFS, formato conservato |
| Riproduzione sul motore reale | ✅ | `--play` con `--exclusive`: posizione avanti a velocità corretta |
| Percorso bit-perfect (24-bit/48 kHz, WASAPI esclusivo) | ✅ **verdetto del motore: bit-perfect** | `--play --exclusive` |
| Copertura dell'intero brano | ⚠️ solo col wrapper | `--probe --seconds 20` segnala la copertura parziale senza |
| Due entry `stsd` e indice `tfhd` | ✅ | file decifrato decodificato da ffmpeg senza errori |
| Durate `mvhd`/`mdhd` derivate dalla playlist | ✅ | ffprobe riporta 9:07 invece di 0:15 |
| Verifica indipendente del file decifrato | ✅ | `ffprobe` alac/48000/24-bit, `ffmpeg` decodifica senza errori, mean −8.3 dB |
| Resampling di percorso quando il dispositivo ha un altro rate | ✅ | `am-audio::resample` test sinc 440 Hz |
| Ricerca catalogo con la sessione salvata | ✅ | `--search "my eyes"` → 10 brani, primo = il brano della sonda |
| Schermata Account nella UI | ✅ compilata e avviabile | `cargo run -p am-app` |
| Motore Hiro: brano intero, 24/48 e 24/192 | ✅ **verificato** | `--probe --engine hiro` su 566322365 e 268443097 |
| File Hiro corretto anche a fine brano | ✅ | ffmpeg: nessun errore, ZCR 0,052 a 4:00 |
| Bit-perfect tramite Hiro | ✅ | `--play --engine hiro --exclusive` → `bit_perfect=true` |
| Slider volume progressivo (step 0.01, 140 px) e seek a rilascio | ✅ | UI |
| Scrub della barra di avanzamento senza conflitto con gli eventi di posizione | ✅ | UI |
| Scorciatoie: spazio, n/p, ←/→ ±5 s, +/− volume | ✅ | UI |
| Resampler: cutoff corretto (upsampling a banda piena) | ✅ | test sinc |
| Posizione = frame inviati al dispositivo (niente look-ahead) | ✅ | `devcheck` 1,02–1,05× su DAC reale |
| Pad del resampler ridotto a 1 frame | ✅ | stessa misura |
| Elenco dispositivi coerente con la modalità (nomi per condivisa, id per esclusiva) | ✅ | `--devices` e `--devices --exclusive` |
| Nomi leggibili dei dispositivi (property store) | ✅ | `--devices` |
| Esclusiva con ripiego al formato di mix del dispositivo | ✅ parziale: apre e suona, ma converte | su FiiO K11 l'esclusiva rifiuta S16/S24/S32 nativi |
| `format_matches_source` onesto (prima sempre vero) | ✅ | `bit_perfect=false` quando converte |
| Kit di verifica fuori linea: `rendercheck` scrive l'uscita del packer in un WAV | ✅ | confronto RMS canale per canale con la sorgente |
| Resampler a guadagno unitario verificato (−24,084 dB in ingresso e in uscita) | ✅ | tono 1 kHz, 48→48 e 48→192 |
| **Formato dei campioni decodificati** (ALAC esce a 32 bit, noi dichiaravamo 24) | ✅ **corretto** | file 24 bit: canali e livelli identici alla sorgente |
| Apertura di file lossless senza larghezza dichiarata | ✅ | ALAC/FLAC → S24, canali sconosciuti → stereo |
| Badge di qualità nei risultati di ricerca (misurata dal manifest) | ✅ | `--scan` usa la stessa sonda |
| Hi-Res 24-bit/192 kHz: decifratura, decodifica, bit-perfect | ✅ **provato** (primo frammento) | `--probe` e `--play --exclusive` su id 268443097 |

## In corso

- **Test su altri brani e generi.** La verifica è stata fatta su un brano ALAC 24-bit/48
  kHz; mancano tracce Hi-Res vere (88.2/96/176.4/192 kHz) per il percorso sopra i
  48 kHz, che è la parte più delicata del progetto.
- **Wrapper.** La verifica ha usato il contesto preshare incorporato, che ha funzionato
  su questo brano. Va provato anche un wrapper reale per capire quando serve davvero.

## Mancante

| Funzionalità | Nota |
|---|---|
| Import cartella con dialogo di sistema | serve `rfd` o shell nativa |
| Download offline persistente | oggi il file decifrato è temporaneo |
| MPRIS / SMTC | esiste il trait `MediaControls`, nessun backend |
| Decodifica Atmos → multicanale | ora si riproduce come E-AC-3 stereo |
| Gestione errori device con retry automatico | oggi solo segnalazione |
| Riproduzione dalla coda Apple con automix reale | il piano esiste, il rendering del time-stretch nel motore no |
| Impostazioni per lingua/testi | fissate in configurazione |
| Wrapper reale | nessuno disponibile: finora basta il preshare |

## Problemi noti

1. **Senza `wrapper` solo i primi ~15 s sono corretti.** Accertato: il primo frammento
   usa la chiave preshare (decodifica pulita, ZCR 0,009), dal secondo Apple passa a una
   chiave per traccia e il decoder rifiuta i frame (`Invalid data found`). Il contesto
   preshare è quindi un ripiego, non una soluzione. Vedi `docs/WRAPPER.md`.
   Attenzione: la sonda misura RMS e picco, non confronta con un riferimento, quindi
   «OK» da solo non prova la correttezza — ora però segnala la copertura parziale.
2. **`rfd_like_pick` restituisce sempre `None`.** Il pulsante "Importa cartella" non
   apre nulla finché non si collega un dialog.
3. **Il replay del buffer di seek.** Dopo un seek il decoder svuota il ring, quindi si
   sente un breve stacco: non è gapless attorno ai seek.
4. **`position_ms` include il buffer.** È la posizione *letta*, non *udita*; la UI
   compensa solo visivamente.
5. **Volume in modalità Pure.** Con volume ≠ 1.0 il percorso non è più bit-perfect:
   viene segnalato, non impedito.
6. **Cambio formato fra due tracce.** Il sink viene riaperto, quindi la transizione non è
   senza interruzioni se il formato cambia.
7. **Nessuna verifica automatica del plaintext.** Mancano vettori campione noti nel
   repository per confrontare i byte decifrati.
8. **Negoziazione del periodo WASAPI euristica.** Su questo endpoint l'inizializzazione
   esclusiva riesce solo con buffer pari al periodo minimo; la ricerca prova alcune
   combinazioni documentate e poi degrada a condiviso. Su altri DAC può servire una
   sequenza diversa.
9. **Primo callback in underrun.** Il sink viene aperto prima che il decoder abbia
   riempito il ring: i primi ~3 ms sono silenzio.

## Limitazioni Apple Music

- Il lossless non è un'API ufficiale: il percorso può rompersi se Apple cambia manifest
  o contesto FairPlay. Tutto l'accesso passa da punti isolati.
- Il developer token è privilegiato ma non nostro: può cambiare forma o essere revocato.
- I testi sincronizzati richiedono l'endpoint web (`amp-api`).
- La disponibilità delle rese dipende da storefront, licenza e account.
- Alcune tracce non hanno alcuna resa lossless: l'app lo mostra, non simula.

## Compatibilità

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

- Nessuna funzionalità dichiarata senza un test o una build che la copra.
- Nessun dato finto presentato come dato Apple.
- Ogni scorciatoia documentata qui sopra, non nascosta.
