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
| Login account: cookie, validazione, sessione su disco, schermata Account | ✅ | `--login` provato fino alla validazione |
| Sonda end-to-end: decifratura, decodifica, formato misurato, RMS | ✅ codice, pronta | `--probe` |

## In corso

- **Riproduzione Apple end-to-end**: il percorso è completo nel codice ma non ancora
  eseguito contro un account reale da questo ambiente. Serve verifica manuale con
  abbonamento attivo e un wrapper raggiungibile.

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
| Verifica con account reale e sonda su un brano | richiede il cookie dell'utente |

## Problemi noti

1. **Serve un servizio di chiavi per il lossless.** Il contesto preshare incorporato è
   indipendente dal contenuto: senza `wrapper` alcune tracce possono produrre plaintext
   plausibile ma errato. La diagnostica PCM non è ancora collegata, quindi il difetto
   si sente come distorsione.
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
