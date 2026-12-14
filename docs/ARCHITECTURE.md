# Architettura

## Principio

Le dipendenze puntano verso il basso e ognuna ha un motivo per esistere. Nessun crate
conosce un livello superiore.

```
am-app
 └── am-ui
      └── am-catalog ──> am-applemusic ──> am-fps
           │                  └──────────> am-auth (sessione Store + FPS)
           │                  └──────────> am-audio ──> am-output
           └── am-db              └──────> am-analysis / am-automix
 └── am-platform / am-config / am-meta / am-local
```

Regole che il compilatore aiuta a tenere:

| Regola | Come |
|---|---|
| La UI non conosce il motore audio | parla con `Services`, riceve solo `Event` |
| Il motore non conosce Apple | `am-audio` non dipende da `am-applemusic` |
| Apple è isolato | un solo crate fa rete e DRM |
| L'automix non tocca l'audio | produce un `Transition`, non campioni |
| Il database non conosce la riproduzione | nessun tipo audio in `am-db` |

## Perché il motore è separato

Il motore audio è il componente che deve sopravvivere a ogni cambio di interfaccia. La
sua API pubblica è `TrackSource` in ingresso ed `Event` in uscita; non sa cosa sia un
brano Apple, una playlist o una view. Grazie a questo confine l'automix e la diagnostica
si testano senza UI e la UI si compila senza dispositivo audio.

## Flusso di riproduzione

```
UI: play(track)
  ├─ locale  → Engine::load_file
  └─ Apple   → AppleTrackSource::open (async)
                 ├─ client.song(id)            → manifest enhancedHls
                 ├─ manifest::select_rendition → resa misurata
                 ├─ KeySource::key             → chiave+IV da SPC/CKC
                 ├─ init + range dei segmenti
                 ├─ fmp4::parse_fragment + am_fps::cbcs
                 └─ canale limitato di frammenti fMP4 in chiaro
Engine::load(source)              (parte dopo il primo frammento)
  ├─ diagnostics::plan  → verdetto e limitazioni
  ├─ ensure_sink        → WASAPI esclusivo / ALSA hw / condiviso
  ├─ decoder thread     → ring buffer lock-free
  └─ packer del sink    → volume, crossfade, conversione finale
```

## Thread

| Thread | Responsabilità | Vincoli |
|---|---|---|
| UI | eventi, disegno | nessuna I/O bloccante |
| control loop motore | sink, comandi, eventi | mai nel callback |
| decoder (uno per deck) | riempie il ring | mai nel callback |
| callback audio / render | consuma il ring | nessuna allocazione, nessun lock lungo |
| runtime Tokio | rete | mai nel callback |

Il packer prende un `parking_lot::Mutex` sul mixer: il control loop non lo tiene mai per
più di un comando e il callback lo rilascia subito dopo la copia.

## Bit-perfect

`diagnostics::plan` confronta formato sorgente e capacità del dispositivo e produce una
lista di `Limitation`. `PathReport::is_bit_perfect` è vero solo con modalità esclusiva,
formato identico e nessun volume/DSP. La UI non calcola il verdetto: lo legge.

La catena di conversione segue la stessa regola: se i formati coincidono i byte passano
intatti; se non coincidono la conversione avviene *una volta sola*, all'ultimo hop, e
`SinkCaps::format_matches_source` diventa falso.

## Sorgenti

`TrackSource` è l'unico ingresso audio:

```rust
trait TrackSource: Send + 'static {
    fn quality(&self) -> SourceQuality;
    fn read(&mut self, out: &mut [u8]) -> Result<usize>;
    fn seek(&mut self, to: Duration) -> Result<()>;
}
```

`FileTrackSource` (Symphonia, anche su stream non seekable) e `AppleTrackSource`
(streaming HLS + FairPlay + seek per segmento) sono implementazioni. Un domani, un
decoder DSD o un tester di rete si aggiungono qui senza toccare il resto.

## FairPlay

`am-fps` implementa il protocollo FairPlay Streaming in Rust puro: costruzione dell'SPC
v2, decodifica del CKC, derivazione della chiave di sessione e decifratura `cbcs`
(AES-128-CBC, sottocampioni `senc`/`tenc`). `am-auth` firma la richiesta FPS con la
sessione Store e la SAP; `am-applemusic` risolve le chiavi per URI e le passa al
decoder. Dettagli e vettori di riferimento sono nei test di `am-fps`.

## Errori

`thiserror` nei crate di libreria con varianti specifiche, `anyhow` solo nel binario.
La UI non fa `unwrap` su percorsi di riproduzione: ogni errore diventa un `Event::Error`
visibile. Il callback audio non può fallire in modo rumoroso, quindi gli errori del sink
si accumulano nello stato e vengono letti dal control loop.
