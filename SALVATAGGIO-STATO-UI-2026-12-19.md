# SALVATAGGIO STATO UI E RIPRODUZIONE — 19 dicembre 2026

Leggere questo file insieme a `MASTER-SALVATAGGIO.md` per riprendere il lavoro.
Lo stato descritto qui è implementato nel working tree, ma **non è stato committato
né pushato in questa fase**. Le modifiche preesistenti alla sync, ai pin e alle playlist
non sono state sovrascritte.

## 1. Obiettivo

Il client Rust deve riaprirsi con lo stesso stato lasciato alla chiusura:
dimensione della finestra, pagina corrente, coda, brano, posizione, trasporto,
shuffle/repeat e volume. Il funzionamento deve rimanere nativo e cross-platform,
incluso Linux.

## 2. File e comportamenti implementati

### Persistenza dello stato

- `crates/am-ui/src/session.rs` gestisce `ui-state.json`.
- Il file contiene ora `window_size` in coordinate **logiche**, `screen`, `queue`,
  `queue_index`, `current_track`, `position_ms`, `shuffle`, `unshuffled`, `repeat` e
  `transport`.
- Il vecchio campo sperimentale `window_physical_size` viene ignorato: non esiste più
  una seconda fonte di dimensione e non ci sono derive DPI tra dimensioni fisiche e logiche.
- I file vecchi senza `screen` si caricano con la Home; i campi sconosciuti non
  impediscono l'apertura.
- Il volume resta in `config.toml` (`audio.volume`). `audio.resume_last_queue`
  controlla il ripristino di coda e riproduzione.

### Finestra nativa

- `vendor/rust-glass/src/app.rs`: `Options` supporta `decorations` e `shrink_to_fit`;
  la finestra viene creata con `LogicalSize`; sono presenti i callback di resize.
- `crates/am-ui/src/glass.rs`: salva e ripristina la dimensione logica, acquisisce
  nuovamente la dimensione alla creazione e a ogni resize e salva allo shutdown.
- Su Windows la finestra borderless viene creata direttamente senza decorazioni;
  fuori Windows restano le decorazioni di sistema.
- Se esiste una dimensione salvata, `shrink_to_fit` è disattivato e il `min_size`
  dinamico non la riduce automaticamente.
- `crates/am-ui/src/chrome.rs` non modifica più le decorazioni dopo la creazione.
- Alla chiusura il dispatcher svuota i messaggi già in coda, raccoglie un'ultima
  posizione del motore e salva config e sessione; il salvataggio finale avviene dopo
  il join del dispatcher, così un ultimo tick non sovrascrive lo stato.

### Ripristino audio

- `crates/am-audio/src/engine.rs` aggiunge `Engine::resume_file` e `Engine::resume`.
  Il caricamento, il seek e il trasporto vengono applicati in un solo giro del
  control loop, senza lasciare una posizione iniziale da zero in mezzo.
- Il motore emette `Event::SeekCompleted` con posizione e durata confermate.
- `crates/am-ui/src/lib.rs` mantiene `pending_restore` finché quel evento non arriva.
  Gli eventi prematuri `Position` e `TransportChanged` non sovrascrivono lo stato
  salvato; dopo la conferma riprendono gli aggiornamenti normali.
- Alla apertura il trasporto viene sempre forzato a `Paused`, anche se il file
  salvato indica `Playing`: posizione, coda e brani restano invariati e la
  riproduzione non parte da sola.
  Un evento `TrackEnded` tardivo di un brano non in riproduzione non fa avanzare
  automaticamente la coda.
- Un'azione esplicita dell'utente annulla il ripristino in corso. Se manca il client
  Apple, il ripristino remoto resta in attesa e viene ritentato dopo un login riuscito.
- La pagina salvata viene riaperta; album, artisti e playlist vengono ricaricati dai
  dati disponibili, non vengono salvati scroll o stati transitori dei moduli.

## 3. Test aggiunti ed eseguiti

- `crates/am-audio/tests/transport.rs`: test del ripristino atomico a 250 ms con
  trasporto `Paused` e conferma `SeekCompleted`.
- `crates/am-tests/tests/ui_playback.rs`: test del ripristino a 5000 ms, eventi audio
  prematuri ignorati, evento di fine brano che non fa avanzare la coda, salvataggio
  di dimensione e schermata e caso `playing` salvato forzato in pausa all'apertura.
- `crates/am-ui/src/session.rs`: round-trip dello stato, dimensione non valida e
  compatibilità con il vecchio file senza `screen`.

Comandi verificati con esito positivo:

```text
cargo check --workspace
cargo test --workspace
cargo build --workspace
git diff --check
```

Resta solo il warning preesistente `unused_mut` in
`crates/am-cloudsync/src/sgcourier.rs:1197`.

## 4. Verifiche ancora da fare manualmente

Non ho eseguito due cicli manuali di chiusura/riapertura della GUI su Windows e Linux,
né una prova con un dispositivo audio reale e uno stream Apple. Prima di considerare
completo il comportamento visivo, l'utente deve provarli. Non è stato fatto un commit
o un push.

## 5. Dati locali e ripresa

Backup preesistenti, non sostituiti:

```text
C:\Users\chris\AppData\Roaming\apple-music-rust\AppleMusicRust\data\ui-state.pre-window-fix.json
C:\Users\chris\AppData\Roaming\apple-music-rust\AppleMusicRust\config\config.pre-window-fix.toml
```

Non ho migrato manualmente il `ui-state.json` reale durante i test: i test usano
directory temporanee. Se serve migrare lo stato attuale, fare prima una copia e
preservare coda, brano, posizione e volume.

Per continuare: leggere questo file, verificare il diff delle modifiche non
committate e poi fare i due cicli GUI manuali indicati sopra.

## 6. Icona dell’applicazione

- L’allegato `apple-music-logo.png` è stato convertito in
  `crates/am-ui/assets/app-icon.png`, con dimensioni 256×256 e canale RGBA.
- `crates/am-ui/src/app_icon.rs` incorpora e decodifica il PNG nel formato
  `WindowIcon` di rust-glass; `crates/am-ui/src/glass.rs` lo passa a `Options.icon`,
  per la finestra e la barra delle applicazioni.
- Il test `app_icon::tests::embedded_icon_has_rgba_pixels` verifica dimensioni e
  buffer RGBA. La build `cargo build -p am-app` è stata completata con esito positivo.


## 7. Upload, qualità audio e conferma playlist (19 dicembre 2026)

- `crates/am-ui/src/widgets.rs`: quando è presente lo spinner o la spunta di
  upload, la colonna audio viene spostata di 24 pixel per lasciare più spazio
  tra l'animazione e la scritta Lossless/Hi-Res.
- `crates/am-ui/src/lib.rs` e `crates/am-ui/src/glass.rs`: le righe locali
  chiedono una misura asincrona al decoder `FileTrackSource`. La label viene
  mostrata solo dopo aver letto codec, sample rate e bit depth del file reale;
  una label pubblicizzata non basta. La cache viene invalidata al refresh della
  libreria e la stessa logica vale per la copia trascinata.
- `crates/am-ui/src/glass/shell.rs`: Elimina nel menu contestuale apre una
  conferma con Annulla/Elimina. L'edit locale o cloud viene inviato solo dopo
  la conferma; Escape e Annulla non eliminano nulla.
- Test aggiunto `local_audio_badge_waits_for_file_measurement`. Sono passati
  `cargo test --workspace`, `cargo build --workspace` e `git diff --check`.
  Restano da verificare manualmente il layout e la modale nella GUI.
