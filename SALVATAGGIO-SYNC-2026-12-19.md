# Sincronizzazione automatica tra dispositivi — 19 dicembre 2026

## Obiettivo

Il client Rust deve riflettere senza un aggiornamento manuale le modifiche fatte all'account
Apple Music da un altro dispositivo: playlist create o eliminate, pin e relativo ordine,
brani aggiunti, rimossi o riordinati e contenuto della libreria cloud. La UI locale non deve
perdere i dati dei file presenti su quel computer.

## Come funziona ora

- Il ciclo UI esistente (`Message::Tick`, ogni 80 ms) avvia `start_account_sync` al massimo
  una volta ogni 5 secondi e solo se l'account è connesso. Non ci sono due snapshot contemporanei.
- Ogni snapshot contiene le playlist dell'account e i pin. La playlist aperta viene letta
  solo se è quella attualmente visibile; la libreria cloud e i Preferiti vengono richiesti
  solo quando la schermata li utilizza.
- `AccountSyncLoaded` ignora i risultati di una generazione precedente, utile dopo accesso,
  disconnessione o cambio account.
- Il confronto della playlist aperta confronta metadati e prefisso dei brani già visualizzati.
  Una playlist con più pagine non viene scaricata integralmente a ogni controllo periodico se
  il primo blocco è invariato.
- Se l'utente cambia schermata mentre una richiesta è in volo, lo snapshot non fa navigare
  indietro e non sostituisce una pagina che l'utente ha già lasciato.

## Pin nativi

La lettura preferisce DAAP, il protocollo usato dai client nativi; REST è solo una riserva
in lettura. Se entrambi i lettori falliscono, i pin già visualizzati non vengono svuotati.
Lo spinner ad arco già presente nella sidebar rimane attivo durante il pin,
la rimozione del pin e la modifica dell'ordine.

Per il movimento DAAP ogni operazione genera un nuovo UUID `ajlp`: riutilizzare il
`positionUUID` dello snapshot fa ignorare l'operazione dal server.

## Protezioni contro le modifiche concurrenti

- `playlist_edit_generation` invalida uno snapshot aperto se una modifica locale è iniziata
  dopo la richiesta.
- `playlist_edit_pending` impedisce anche di avviare una nuova richiesta della playlist aperta
  mentre una modifica locale è in volo: il server potrebbe non averla ancora applicata.
- I risultati di aggiunta, rimozione, riordino ed eliminazione chiudono il contatore, anche in
  caso di errore. Il prossimo snapshot riequilibra la UI con lo stato reale del server.

## Libreria cloud e Preferiti

- `Catalog::apple_library_songs` segue tutte le pagine di `/v1/me/library/songs`.
- La UI tiene separati `local_tracks` e `account_tracks`; `tracks` è la vista combinata.
  Un gemello locale ha precedenza sul gemello cloud. Il confronto usa id oppure titolo,
  artista, album e durata compatibile (±3 secondi), così due versioni diverse non vengono
  fuse per errore.
- `Catalog::apple_favourites_from_library` usa `/v1/me/ratings/songs?ids=...` in blocchi e
  considera preferiti solo le valutazioni `1`. L'endpoint `/v1/me/favorites` ha restituito 404
  nella verifica live; non viene usato per costruire la lista.
- I brani libreria con solo id `i.` e senza id catalogo non possono essere valutati attraverso
  questo endpoint: il preferito locale resta supportato, ma non viene simulato un sincronismo
  con il server per loro.
- L'attivazione o disattivazione di un preferito chiama l'endpoint di
  valutazione Apple per i brani catalogo e conserva anche la cache locale. In caso di errore lo stato ottimistico viene riequilibrato.
- Album, artisti e cronologia locale non vengono sovrascritti dal server: restano dati del
  dispositivo. La sincronizzazione automatica riguarda la vista brani cloud, i Preferiti,
  le playlist, i pin e il contenuto della playlist aperta.

## File principali

- `crates/am-ui/src/lib.rs`: snapshot periodici, generazioni e unione di libreria e Preferiti.
- `crates/am-ui/src/collections.rs`: Preferiti locali e valutazioni Apple, con riconciliazione.
- `crates/am-ui/src/playlist_edit.rs`: operazioni in corso e generazioni delle modifiche.
- `crates/am-catalog/src/lib.rs`: lettura libreria cloud, valutazioni a blocchi e modifica.
- `crates/am-applemusic/src/client.rs`: `song_ratings` per il blocco delle valutazioni.
- `crates/am-cloudsync/src/daap.rs` e `crates/am-catalog/src/lib.rs`: pin DAAP nativi.

## Verifiche

Comandi eseguiti con esito positivo durante lo sviluppo:

```text
cargo check -p am-ui
cargo test -p am-ui account_sync_tests -- --nocapture
cargo test -p am-catalog apple_favourites_use_only_positive_catalog_ratings -- --nocapture
cargo test --workspace
cargo build --workspace
```

I test nuovi verificano il gemello locale senza duplicati, la distinzione delle durate e il
filtro delle valutazioni Apple positive. Il workspace ha un avviso preesistente `unused_mut` in
`crates/am-cloudsync/src/sgcourier.rs:1197`.

La compilazione Linux non è ancora stata eseguita. La prova visiva con un secondo dispositivo
è in corso: al momento l'app è stata avviata con la nuova compilazione e ha caricato 16 playlist e 3
pin; non si considera verificata la sincronizzazione tra dispositivi finché l'utente non
conferma il risultato con una modifica reale da iOS o da un altro client.

## Prova consigliata

1. Creare una playlist dal nostro client e verificare che compaia nella sidebar di questo
   client entro il ciclo di aggiornamento, senza ricaricare l'app.
2. Da iOS, pinnare, rimuovere il pin e riordinare le playlist; verificare ordine e spillo anche qui.
3. Aprire una playlist qui, aggiungere, rimuovere o riordinare un brano da iOS e controllare
   che la lista si aggiorni senza perdere la paginazione.
4. Caricare un brano personalizzato da un altro dispositivo e aprire Brani: il brano cloud deve
   comparire, senza duplicare il gemello locale quando è presente.
5. Verificare Preferiti con una valutazione fatta da un client che supporti la valutazione Apple.

Non committare `session.json`, token, cookie o catture contenenti credenziali.


## Brani custom: gemello cloud e aggiunta alle playlist

- `Catalog::find_cloud_twin` ora usa `apple_library_songs`, che segue tutte le
  pagine di `/v1/me/library/songs`; il vecchio lookup si fermava ai primi 100
  brani e perdeva i brani custom caricati più in là.
- Il confronto usa titolo e artista; per un brano custom accetta anche
  metadati dell’artista mancanti o diversi quando titolo e durata sono
  compatibili (±3 secondi). Il fallback non si applica a un brano catalogo
  con artista diverso.
- Il gemello restituito conserva l'ID REST opaco `i.…`, quello richiesto
  dall'endpoint delle playlist; il `cloud-id` numerico SGCourier non viene
  convertito artificialmente.
- Test aggiunti: `cloud_twin_matching_handles_custom_metadata` e
  `cloud_twin_lookup_follows_all_library_pages` (gemello nella seconda pagina).
- `cargo test --workspace`, `cargo build --workspace` e `git diff --check`
  sono passati. Non è stato effettuato un upload reale: durante i probe la
  libreria è cambiata e la verifica live non è stata completata.

## Brani custom: artwork, hash e ordine SGCourier

- `TrackUpload` porta l'artwork embedded o personalizzato; il work-loop calcola
  gli hash e carica audio e artwork con i PUT presigned separati.
- Nel client ufficiale lo SHA256 di `hash-track` audio esclude il tag ID3v2,
  mentre MD5, `file-size` e il PUT coprono l'intero file. Il client Rust ora
  replica questa distinzione; artwork usa i byte dell'immagine.
- I report contengono solo gli asset richiesti dal server, `artist-name` quando
  disponibile (con fallback dai tag) e i campi nativi del report fingerprint.
  Non viene più inviato `lacks-cover-art` né un `response-code` top-level in
  `upload-track`.
- Il loop replica il poll `downloadRequests` tra report: se la prossima azione
  è già in coda, esegue prima l'eventuale PUT; l'azione `complete` non genera
  un report e il loop si chiude su `all-work-completed`.
- Ultime verifiche: `cargo test --workspace` passato; build completa passata
  con `cargo build --workspace --target-dir <scratch>/target-verify`. La build
  nel target normale era bloccata dall'eseguibile dell'app già aperta.
- L'upload non viene più dichiarato completato senza `all-work-completed`;
  anche gli errori di `getLibraryUpdateResponse` finale vengono propagati invece
  di essere silenziati.
- Non è stato fatto un upload live in questa verifica: la prova su iOS resta
  necessaria per confermare copie, sincronizzazione e aggiunta alla playlist.
