# Architettura

## Principio

Le dipendenze puntano verso il basso e ognuna ha un motivo per esistere. Nessun crate
conosce un livello superiore.

```
am-app
 └── am-ui
      └── am-catalog ──> am-applemusic ──> am-fairplay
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
                 ├─ KeySource::template        → contesto FairPlay
                 ├─ GET init + range segmenti
                 ├─ fmp4::parse_fragment + am_fairplay::decrypt
                 └─ file fMP4 in chiaro (temp)
Engine::load(source)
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

`FileTrackSource` (Symphonia) e `AppleTrackSource` (fetch + decifratura + file temp)
sono implementazioni. Un domani, un decoder DSD o un tester di rete si aggiungono qui
senza toccare il resto.

## FairPlay

`am-fairplay` è Temari vendorizzato: un confine `(template, ciphertext) → plaintext`.
Tutto il resto — trasporto, cache, rinnovo, struttura del manifest — resta fuori. Il
template arriva da un `KeySource`: `WrapperKeySource` (rete) o `EmbeddedKeySource`
(contesto preshare incorporato). Il crate non fa rete e non decide politiche.

## Errori

`thiserror` nei crate di libreria con varianti specifiche, `anyhow` solo nel binario.
La UI non fa `unwrap` su percorsi di riproduzione: ogni errore diventa un `Event::Error`
visibile. Il callback audio non può fallire in modo rumoroso, quindi gli errori del sink
si accumulano nello stato e vengono letti dal control loop.
