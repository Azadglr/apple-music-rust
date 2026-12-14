# FASE ZERO — Studio di fattibilità: Apple Music Lossless da un client desktop indipendente

> **Esito in una riga.** La riproduzione Apple Music **Lossless e Hi-Res Lossless** da
> un'applicazione desktop di terze parti scritta in Rust su **Windows e Linux** è
> tecnicamente possibile, ma **non esiste un percorso ufficialmente supportato** per
> ottenerla: le API pubbliche espongono metadati e manifest HLS, mentre i campioni
> arrivano cifrati con FairPlay Streaming SAMPLE-AES. Il progetto adotta quindi un
> percorso **ibrido e verificabile**: API web Apple per catalogo/autenticazione,
> manifest `enhancedHls` per la resa reale, **decifratura FairPlay locale** e
> decodifica ALAC nativa, con uscita bit-perfect. Il percorso ufficiale residuo
> (MusicKit JS in WebView2) resta disponibile come fallback ma **non** è la base del
> progetto, perché si ferma a AAC 256 kbps.

Data dello studio: 2026-12-14. Ambito: app desktop nativa Rust, Windows 10/11 e Linux.

> **Aggiornamento 2026-12-14.** La sezione 4 e le parti su Temari e sul servizio
> `wrapper` sono storiche. Il percorso effettivamente implementato è FairPlay Streaming
> standard (SPC v2 → CKC → AES-128-CBC `cbcs`) in `am-fps`, senza wrapper né Python;
> dettagli e verifiche in `DEVELOPMENT.md`, quarta e settima parte.

---

## 1. Metodo

1. Lettura del codice di tre implementazioni di riferimento (AppleMusicDecrypt,
   Temari, Sidra) e ricostruzione dei loro contratti reali.
2. Verifica di cosa espone Apple ufficialmente (MusicKit, Apple Music API REST,
   MusicKit JS) e di cosa **non** espone.
3. Classificazione dei livelli di qualità realmente presente nei manifest Apple.
4. Analisi delle primitive DRM coinvolte e dei requisiti di piattaforma.
5. Decisione architetturale con percorso primario, fallback e criteri di verifica.

Le affermazioni sono marcate come **[FATTO]** (verificato in codice o documentazione),
**[INFERENZA]** (dedotto, con base dichiarata) o **[IPOTESI]** (da validare a runtime).

---

## 2. Cosa offre Apple ufficialmente

| Superficie | Cosa espone | Riproduzione audio completa | Note |
|---|---|---|---|
| **Apple Music API (REST)** `api.music.apple.com` | Catalogo, ricerca, album, artisti, playlist, libreria, preferiti, raccomandazioni, testi | ❌ | Restituisce metadati e URL di asset; nessun PCM. Serve un developer token JWT + `Music-User-Token`. |
| **MusicKit for Swift** | Player completo, DRM gestito da Apple | ✅ | Solo iOS/macOS. Nessun binding Windows/Linux. |
| **MusicKit JS** | Player completo nel browser, DRM via EME (Widevine/PlayReady) | ✅ (AAC) | Richiede un motore browser; il web player è limitato a **AAC 256 kbps**. |
| **MusicKit for Android** | SDK non aggiornato, AAR proprietario non ridistribuibile | ✅ | Non utilizzabile direttamente da Rust desktop. |
| **HLS `enhancedHls`** (estensione web) | Manifest con **tutte** le rese: `alac`, `alac-hires`, `ec3`/`ac3` Atmos, `aac`, `aac-binaural`, `aac-downmix` | ❌ da sola | I campioni restano cifrati FairPlay. |

**Conclusione del punto 2.** Nessuna delle superfici ufficiali consegna campioni
audio utilizzabili da un decoder di terze parti su Windows/Linux:

- MusicKit Swift non esiste fuori da Apple;
- MusicKit JS è ufficiale ma (a) impone un browser incorporato e (b) è limitata a
  AAC 256 kbps **[FATTO: documentazione di settore e test di progetto, §7]**;
- l'API REST è solo metadati.

La nota pubblica più citata è esplicita: *«There's no API to support that — the
built-in Music app is the only one that gets to use it»* (Stack Overflow, su accesso
diretto allo stream) — vedi §12.

---

## 3. Cosa contiene realmente un manifest Apple Music

Il manifest master (`enhancedHls`) espone una variante per ogni resa, con l'identità
del codec e della qualità **codificata nell'`EXT-X-MEDIA` group id** e negli extra:

```
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio-alac-stereo-44100-24",...,SAMPLE-RATE=44100,BIT-DEPTH=24
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio-alac-stereo-192000-24",...   <- Hi-Res
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio-stereo-256",...               <- AAC 256
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio-atmos-ec3-768",...            <- Atmos
```

Grammatica ricostruita dalle regex di AppleMusicDecrypt
(`src/types.py:57-63`, `CodecRegex`):

| Famiglia | Forma dell'id | Esito |
|---|---|---|
| ALAC lossless | `audio-alac-stereo-\d{5,6}-\d{2}` | sample rate 44100…192000, bit depth 16/24 |
| Hi-Res Lossless | stessa forma con sample rate > 48000 | 88.2 / 96 / 176.4 / 192 kHz |
| Atmos | `audio-(atmos|ec3)-\d{4}` | E-AC-3 JOC |
| Dolby Digital | `audio-ac3-\d{3}` | AC-3 |
| AAC | `audio-stereo-\d{3}` | 256 kbps tipico |
| AAC binaurale / downmix | `audio-stereo-\d{3}-(binaural|downmix)` | varianti spaziali |

**[FATTO]** Il bit depth e il sample rate sono dichiarati *nel manifest*, quindi la
qualità reale di un brano è **misurabile**, non presunta. Questo è il fondamento
della regola «non mostrare badge Hi-Res se la sorgente non ce l'ha».

**[FATTO]** La playlist media ALAC serve l'intero brano come **un solo file fMP4**,
con i segmenti espressi come `EXT-X-BYTERANGE` sullo stesso file; il primo
segmento è di inizializzazione, i successivi sono frammenti audio
(`apple-music-decrypt/src/hls.py:83-95`).

---

## 4. La protezione: FairPlay Streaming SAMPLE-AES

### 4.1 Struttura

**[FATTO]** Le tracce sono cifrate con il metodo dichiarato
`#EXT-X-KEY:METHOD=SAMPLE-AES,KEYFORMAT="com.apple.streamingkeydelivery"` e URI
`skd://…;c<NN>`. Il suffisso della chiave identifica la resa:

| Suffisso | Resa |
|---|---|
| `c6` | preshare / default |
| `c22` | AAC |
| `c23` | **ALAC** |
| `c24` | Atmos, downmix, binaurale |

**[FATTO]** La chiave `c6` con ID fittizio `skd://itunes.apple.com/P000000000/s1/e1`
è il **contesto preshare**, indipendente dal contenuto. Le tracce reali usano
`c23` (o `c24`) con l'ID adam reale.

### 4.2 Cosa serve per decifrare

FairPlay non è AES standard con una chiave statica: il decrypt di ogni campione è
una catena di round table-driven, derivata dal *contesto preshare* e dallo stato per
brano. Il contesto è composto da:

- `ctx`: 32 KiB di tabelle (S-box e T-table);
- `state`: 8 KiB di stato iniziale;
- cinque registri seed (`rdx`, `rcx`, `rax`, `r9`, `rbp`).

**[FATTO]** Temari reimplementa l'intera catena in Rust puro, senza dipendenze, MIT
(`temari/src/rounds.rs`, `rounds_gen.rs`), e funziona identicamente su Windows,
Linux e macOS perché non contiene alcun `cfg` di piattaforma
(`grep -r "cfg(" src/*.rs` → 0 hit). Il decrypt è per-campione, ogni unità è
indipendente (`rounds.rs:129`), l'allineamento a 16 byte è rispettato con
pass-through della coda.

**[FATTO]** Il contesto **non è auto-generabile**: viene estratto dall'implementazione
Apple. Il servizio `wrapper` (Android/libfairplay + Frida) lo fornisce via HTTP per
`(adamId, skd uri)`.

### 4.3 Percorsi di decifratura disponibili

| Percorso | Primitive | Rese raggiungibili | Portabilità | Stato |
|---|---|---|---|---|
| **Widevine CENC** (endpoint `webplayback`) | AES-CBC + device blob L3 | AAC soltanto | alta (`pywidevine`-like, Rust fattibile) | maturo |
| **FairPlay con contesto estratto** (Temari) | round chain table-driven | **ALAC 16/44.1 → 24/192, Atmos** | **totale** (CPU pura) | maturo |
| **FairPlay CDM reale** (libfairplay Apple/Android) | CDM binario | tutte | richiede binario per piattaforma | non ridistribuibile |
| **MusicKit JS in WebView2** | CDM del motore Edge | AAC 256 | Windows ok, Linux problematico | ufficiale |

**[FATTO]** Le rese ALAC compaiono **solo** nel ramo FairPlay: il ramo Widevine
serve AAC. Quindi **il lossless richiede necessariamente la decifratura FairPlay**.

**[FATTO]** La decifratura FairPlay locale è indipendente dalla piattaforma: sul
Linux, dove non esiste client Apple e il web player non ha Widevine, questo è
**l'unico** percorso verso il lossless.

---

## 5. Autenticazione e autorizzazione

**[FATTO]** Servono due credenziali, entrambe ricavabili dal flusso web:

1. **Developer token**: JWT ES256 con `iss = "AMPWebPlay"`, incorporato nel bundle
   JS di `music.apple.com`; si estrae con una regex dal file `index~*.js`
   (`apple-music-decrypt/src/api.py:98-103`). Scade (~1 giorno), va rinnovato.
   È un token *privilegiato* rispetto a uno self-service: abilita anche endpoint
   `amp-api` come `extendedAssetUrls` e `lyrics`.
2. **Music-User-Token**: cookie `media-user-token` del dominio `.music.apple.com`,
   necessario per libreria, preferiti e per la riproduzione legata all'account.

**[FATTO]** Il client `amp-api.music.apple.com` richiede `Origin: https://music.apple.com`
e uno User-Agent browser, altrimenti rifiuta.

**[FATTO]** Il login avviene sul lato servizio/account; il client non implementa SRP.
Nel nostro caso: importazione cookie dal browser o login delegato.

---

## 6. Matrice di piattaforma

| Requisito | Windows 10/11 | Linux (Ubuntu/Fedora/Arch) |
|---|---|---|
| Enumerazione dispositivi | ✅ WASAPI/MMDevice | ✅ ALSA, PipeWire |
| Uscita esclusiva | ✅ WASAPI Exclusive | ✅ ALSA `hw:` diretto; PipeWire con `api.alsa.*` |
| Bit-perfect reale | ✅ con Exclusive + formato nativo | ✅ con `hw:` senza mixer; ⚠️ PipeWire può ricampionare |
| Cambio sample rate per brano | ✅ `IAudioClient::Initialize` per formato | ✅ `snd_pcm_hw_params` per formato |
| Notifica al SO dei metadati | ✅ SMTC | ✅ MPRIS |
| Percorso ufficiale Apple | ⚠️ solo WebView2 + MusicKit JS (AAC) | ❌ nessun client ufficiale; nessun Widevine di sistema |
| **Percorso FairPlay locale** | ✅ indipendente da driver/CDM | ✅ indipendente da driver/CDM |
| Codec ALAC / Hi-Res | ✅ Symphonia | ✅ Symphonia |
| Note | WASAPI condiviso ricampiona: serve Exclusive per bit-perfect | Distribuzioni con PipeWire-only richiedono configurazione; documentato |

**[FATTO]** Su Windows il mixer condiviso (WASAPI Shared) applica sempre conversione
di formato e missaggio: il bit-perfect richiede modalità esclusiva.
**[FATTO]** Su Linux, l'accesso `hw:` bypassa PipeWire/PulseAudio; è il percorso
diretto documentato, con l'avvertenza che occupa il dispositivo.

---

## 7. Cosa **non** è realizzabile con interfacce ufficiali

| Funzionalità | Ufficiale | Motivo |
|---|---|---|
| PCM Lossless da Rust desktop | ❌ | nessun SDK |
| Hi-Res 24/192 | ❌ | non esposta fuori da MusicKit nativo |
| Bit-perfect / esclusiva | ❌ | il player è nel motore Apple (WebView) |
| Verità sulla qualità in riproduzione | ❌ | `audioTraits` descrive le rese *supportate*, non quella in uso **[FATTO: Sidra docs, §438-441]** |
| Automix / crossfade sui flussi Apple | ❌ | nessun hook sul mixer MusicKit |
| Cache offline lossless | ❌ | solo nel player ufficiale |
| Lettura testi sincronizzati | ⚠️ | endpoint web-only |
| Catalogo/libreria/preferiti | ✅ | API REST |

---

## 8. Analisi delle implementazioni di riferimento

### 8.1 AppleMusicDecrypt (AGPL-3.0, Python)

Architettura a strati: `url` (parsing link) → `api` (amp-api, token, CDN) →
`hls` (selezione resa) → `mp4` (parser ISO-BMFF proprio) → `decrypt` (template
FairPlay) → `save`/`mux`. Comunicazione con un demone `wrapper` via HTTP JSON
(`/m3u8`, `/key`, `/license`). Elaborazione asincrona con `httpx` e semafori;
decifratura in streaming per frammento con pool parallelo; integrità verificata
strutturalmente. **Da riusare:** il contratto del manifest, la selezione della resa
per suffisso di chiave, la separazione netta rete/crypto/container, il modello di
qualità misurata. **Da non riusare:** il parsing JSON con pydantic e il TUI.

### 8.2 Temari (MIT, Rust)

Libreria pura: `rounds`/`rounds_gen` (catena di decifratura), `template` (parsing
contesto), `pool` (pool di worker), `stream` (decifratura incrementale ordinata),
`ffi` (ABI C). Zero dipendenze, zero `unsafe` non motivato, nessuna rete.
**Decisione:** vendorizzare i sorgenti come crate interno `am-fairplay`, mantenendo
copyright e licenza MIT; l'ABI C non ci serve (siamo nello stesso processo).
**Da riusare:** il confine `(template, ciphertext) → plaintext`, il pool e lo
stream, l'idea di stato resettato per campione.

### 8.3 Sidra (Blue Oak, Electron)

Non contiene UI propria: carica `music.apple.com` in Chromium con CDM CastLabs e
inietta CSS/JS. **Lezione:** il percorso basato su browser è la scorciatoia, ma non
dà controllo su formato, buffer, esclusiva né DSP. **Da riusare (UX):** struttura
sidebar, barra player con livello di sfondo dedicato, sistema di temi a 12 slot
semantici, memoria dell'ultima pagina, stepper volume a 5%/100 px, indicatore di
qualità assente da migliorare, gestione del focus e dei live region.

---

## 9. Decisione architetturale

**Adottato: percorso nativo FairPlay.**

```
import cookie ──┐
                ├─> AppleMusicClient ──> enhancedHls manifest
token scrape  ──┘        │                      │
                         │                      ├─> QualityReport (resa misurata)
                         │                      │
                         └─> wrapper /key ──> Template (ctx+state+regs)
                                      │
   CDN byte-range ──> fMP4 demux ──> am-fairplay ──> ALAC decoder ──> ring buffer
                                                                          │
                                    WASAPI Exclusive / ALSA hw ───────────┘
```

Motivazioni:

1. È **l'unico** percorso che raggiunge ALAC e Hi-Res su entrambe le piattaforme.
2. Non richiede binari Apple, né licenze CDM, né un browser incorporato.
3. La resa è scelta **leggendo il manifest**, quindi la qualità dichiarata è vera.
4. Consente bit-perfect perché controlliamo formato, buffer e dispositivo.
5. È ispezionabile: ogni stadio può essere misurato e testato sui campioni.

Rischi accettati e mitigazioni:

| Rischio | Mitigazione |
|---|---|
| Il token web cambia forma | estrattore isolato + token manuale in configurazione; l'app resta utilizzabile con token incollato |
| Il servizio `wrapper` non è disponibile | `KeySource` è un trait; implementati `WrapperKeySource` (reale) e `EmbeddedTemplateSource` (degradato, preshare) |
| Apple cambia il manifest | parser difensivo + test con manifest reali registrati |
| Contesto scaduto → plaintext errato **senza errore** | diagnostica PCM (RMS, DC, clipping) + test di round-trip con vettori noti |
| FairPlay richiede conoscenza non documentata | vendorizzato e isolato: se si rompe, si aggiorna un solo crate |

### Percorso secondario (fallback documentato)

`MusicKit JS in WebView2/WebKitGTK` come *provider di sola riproduzione AAC* quando
la decifratura locale non è disponibile. Non è la base del prodotto perché non
permette controllo di qualità.

---

## 10. Requisito di verifica (definition of done)

La fattibilità è considerata **provata** solo quando, sulla stessa macchina:

1. un brano ALAC 24/192 viene riprodotto da CDN Apple e il formato di uscita
   coincide bit-per-bit con il formato del manifest;
2. i campioni PCM prima e dopo il ring buffer sono identici quando non è attivo
   alcun DSP;
3. il cambio di sample rate fra due brani di sample rate diverso avviene senza
   risampling del contenuto;
4. lo stato di diagnostica riporta correttamente sorgente, percorso e limitazioni.

Il punto 2 è coperto dal test `unity_volume_path_is_sample_exact` del crate
`am-audio`: i campioni attraversano il percorso a volume 1.0 e devono uscire identici.

### Esito verificato (2026-12-14)

Su un brano ALAC 24-bit/48 kHz da account reale:

- manifest letto, resa lossless selezionata, frammenti scaricati e decifrati con il
  contesto preshare incorporato (nessun wrapper);
- 98.298 frame decodificati, RMS −7 dBFS, formato conservato;
- file decifrato validato in modo indipendente: `ffprobe` riporta `alac/48000/24-bit`,
  `ffmpeg` lo decodifica senza errori (mean −8.3 dB);
- riproduzione sul motore reale con WASAPI esclusivo a 24-bit/48 kHz, verdetto del
  motore: **bit-perfect**.

Il punto 3 è coperto dalla riapertura del sink quando cambia il formato. Il punto 1
resta verificato solo a 48 kHz: le rese 88.2–192 kHz non sono ancora state provate.

---

## 11. Conformità e licenze

| Componente | Licenza | Uso |
|---|---|---|
| hiro | AGPL-3.0-only | porte e riuso di protocolli ADI/SAP/login/provisioning in `crates/am-auth`, avviso in `LICENSE-THIRD-PARTY.md` |
| kotone | MIT | port di FairPlay Streaming in `crates/am-fps`, avviso in `crates/am-fps/LICENSE-kotone` |
| AppleMusicDecrypt | AGPL-3.0 | solo riferimento architetturale (nessun codice copiato) |
| Sidra | Blue Oak 1.0.0 | solo riferimento UX |
| Progetto | MIT OR Apache-2.0 | codice originale; i moduli derivati da hiro restano AGPL-3.0-only |

---

## 12. Fonti

- Apple Music API — <https://developer.apple.com/documentation/applemusicapi/>
- MusicKit per iOS/macOS, MusicKit JS — documentazione Apple
- FairPlay Streaming — panoramica e flusso SPC/CKC — documentazione Apple / EZDRM
- Limite «no API per lo stream» — Stack Overflow, discussione su accesso ai flussi
- Limitazione del web player a AAC — stampa di settore (2026)
- AppleMusicDecrypt — <https://github.com/WorldObservationLog/AppleMusicDecrypt>
- Temari — <https://github.com/WorldObservationLog/Temari>
- wrapper — <https://github.com/WorldObservationLog/wrapper>
- Sidra — <https://github.com/wimpysworld/sidra>
- Tabella codec e varianti `alac-hires` — scheda `gamdl` su PyPI
