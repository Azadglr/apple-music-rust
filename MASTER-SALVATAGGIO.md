# MASTER SALVATAGGIO — apple-music-rust / upload brani custom su server Apple

## Ripresa stato UI e riproduzione (19 dicembre 2026)

Per dimensione finestra, pagina corrente, coda, posizione, trasporto e volume leggi
[SALVATAGGIO-STATO-UI-2026-12-19.md](SALVATAGGIO-STATO-UI-2026-12-19.md).
Contiene anche i test eseguiti e le verifiche GUI ancora da fare.

## Aggiornamento sincronizzazione tra dispositivi (19 dicembre 2026)

Per il refresh automatico di playlist, pin, libreria cloud e Preferiti leggi
`SALVATAGGIO-SYNC-2026-12-19.md` prima di modificare questi comportamenti.

## Aggiornamento pin nativi (19 dicembre 2026)

Per protocol DAAP, catture reali, bug del move e stato dei test dei pin leggi
`SALVATAGGIO-PIN-2026-12-19.md` prima di modificare il sync dei pin.

Data: 18 dicembre 2026 (sera). Scritto al termine della sessione, DOPO aver fermato
tutti i processi di cattura, il loop cron e i hook. Per riprendere: leggere QUESTO file
prima di qualquer altra cosa.

## 1. Obiettivo
Client Apple Music cross-platform (Windows + Linux) in Rust con **upload reale di brani
custom sui server Apple**, senza matching, come fa il client ufficiale: i brani custom
devono essere trattati come brani normali (aggiungibili alle playlist cloud dell'account,
riordinabili). L'upload deve avvenire dall'interfaccia dell'app (GUI), con indicador
a cerchio/spunta sullo brano.

## 2. Vincoli dell'utente (SEMPRE validi)
- NON chiedere conferme per ogni comando (chiede una sola conferma iniziale, poi proceed).
- L'utente è impaziente: andare dritti al punto, non fare recap lungi.
- Funzionamento anche su Linux (no dipendenze Windows-only).
- Niente matching: upload diretto sui server Apple.
- Comunicare in italiano.

## 3. Stato del progetto (C:\Users\chris\RustroverProjects\apple-music-rust)
Workspace Rust. Crate principali:
- `crates/am-auth/` — login, ADI (anisette), SAP (`src/sap.rs`), session store.
- `crates/am-cloudsync/` — sync cloud. **`src/sgcourier.rs`** = implementazione del
  protocollo reale SGCourier/UCGovernor (~1000 righe). `src/upload.rs` = upload_track
  che dele ad sgcourier::upload_track. `examples/upload_real.rs` = test CLI upload.
  `examples/sap_probe.rs` (in am-auth) = probe sessione SAP.
- `crates/am-ui/`, `crates/am-catalog/` — UI (spinner/spunta già presenti ~riga 620 lib.rs).

Stato build: `cargo check -p am-cloudsync` pulito al momento del salvataggio.

## 4. Catture del client ufficiale (dove sono)
Scratch: `C:\Users\chris\.vibe\scratch\a40f8703-6d1d-4fce-b2c6-9ddc611bd03d\`
- `capture/agent/*_out_*.bin` — header+body HTTP richieste del client reale (hook schannel).
- `capture/resp/2593_in_2657.xml`, `2596_in_2660.xml`, `2599_in_2663.xml`,
  `2604_in_2668.xml`, `2607_in_2671.xml`, `2612_in_2681.xml`, `2615_in_2684.xml` —
  **RISPOSTE reali** delle richieste chiave (NON ancora analizzate: primo passo alla ripresa).
- `capture/found/all_request_bodies.txt` — TUTTI i body delle richieste decompressi.
- `capture/real_cookie.txt`, `capture/real_token.txt` — cookie e X-Token estratti dalla
  cattura 2594 (per test A/B).
- `capture/our_req.bin` — dump dell'ultima nostra richiesta (AM_DUMP_REQ).
- `progress-upload.md` — documentazione lunga del protocollo (pre-ESAME).
- `re-am/` — reverse engineering Ghidra (progetto C:/Users/chris/AppData/Local/Temp/am-re,
  script in re-am/scripts/, JAVA_HOME C:/Program Files/Eclipse Adoptium/jdk-25.0.5.10002-hotspot,
  GHIDRA_HEADLESS_MAXMEM=24G). analyzeHeadless con -postScript dump_re_functions.py.

Sessioni hook chiuse: run_schannel.py, run_hook.py, run_cfnet.py, monitor_upload.py,
watch_agent.py — TUTTI FERMATI (verificato: nessun python.exe residuo).
AppleMusic.exe e AMPLibraryAgent.: CHIUSI (Get-Process vuoto).

## 5. Sequenza reale catturata (client AMPLibraryAgent 1.7.3)
1. GET `https://s.mzstatic.com/sap/setupCert.plist`
2. POST `https://fpinit.itunes.apple.com/v1/signSapSetup` — **autenticato**: cookie store
   completo + X-Token + X-Apple-Cuid + X-Apple-I-MD/-MD-M/-MD-RINFO + User-Agent
   AMPLibraryAgent/1.7.3 + Content-Type application/x-apple-plist + Content-Length 631
   + header `X-Apple-Client-Application: com.apple.AMPLibraryAgent`. Body = plist XML con
   `<key>sign-sap-setup-buffer</key><data>base64(packet)</data>`.
3. POST `https://genius-3.itunes.apple.com/SGCourier/shouldPreFingerprint/?dsid=<dsid>`
   → risposta 200 `{should-pre-fingerprint:false}`.
4. POST `https://genius-3.itunes.apple.com/WebObjects/UCGovernor.woa/wa/requestCloudLibraryUpdate`
   → risposta con url di upload (genius-upload-2) + update-id.
5. POST `https://genius-upload-2.itunes.apple.com/updateLibrary/?cuid=...&update-id=...&troveid=...`
   con dict completo della traccia.
6. POST `.../wa/checkCloudUpdateStatus` (polling).
7. GET/POST `https://genius-download-2.itunes.apple.com/getLibraryUpdateResponse/?cuid=...&update-id=...`
8. POST `https://genius-download-2.itunes.apple.com/SGCourier/downloadRequests/?troveid=...&cuid=...`
   → azioni server-driven: hash-track, prepare-fingerprint, upload-fingerprint,
   prepare-track, upload-track (PUT presigned AWS SigV4 su store-XXX.blobstore.apple.com).
9. POST `.../SGCourier/uploadResponses/?troveid=...&cuid=...`.

## 6. BODY base (identico nel client reale, da all_request_bodies.txt)
Chiavi: auto-update=true, cloud-incremental-update=true, cloud-manual-update=false,
cuid, incremental=false, itunes-match-protocol-version=16, itunes-platform=Windows,
itunes-version=1.7.3.57, library-name, machine-name, min-compatible-version=1,
min-itunes-match-compatible-version=4, **num-tracks** (solo in requestCloudLibraryUpdate),
protocol-version=1, **signature-generation-capable=true**, sims-are-optional=true, troveid.
updateLibrary aggiunge: persistent-library-id, itre=0, tracks[dict traccia].
checkCloudUpdateStatus aggiunge: update-id.

## 7. FIRMA SAP — SCOPERTE CHIAVE DI QUESTA SESSIONE
- Header `X-Apple-ActionSignature` presente nel client reale su **tutte** le richieste
genius: requestCloudLibraryUpdate, updateLibrary, checkCloudUpdateStatus,
SGCourier/downloadRequests, SGCourier/uploadResponses. (shouldPreFingerprint e
getLibraryUpdateResponse: non firmate.)
- Envelope decodificato: `[02 | nonce16 | prev16 | blob_len u32be | blob464B | tail9B]`
  = **510 byte** totali. Il nostro `am_auth::sap::sign()` produce i primi **501B**;
  il tail è la **costante di 9 byte `01 04 04 02 01 00 0d ab 5e`**, identica su TUTTE
  le firme catturate (0099, 0101, 0104, 0108, 0112, 0119, 2594, 2597, 2602, 2608, 2613,
  2628). Test CRC (crc_hqx/crc32/adler su packet e blob) → NESSUN match: è costante,
  non un checksum.
- Blob SAP diverso tra sessioni → il client rifà il setup a ogni avvio (effimero).
- Body delle richieste genius = **gzip XML plist**, Content-Encoding: gzip,
  Content-Type: application/x-apple-plist. Header identici al nostro (diff fatto:
  accept-encoding/content-length/host/encoding aggiunti da reqwest, normali).
- Cookie del client reale vs nostro: mancano nel nostro 6 chiavi
  (`amia-<dsid>`, `cmrc_shld_mk_ck`, `hsaccnt`, `mzf_in`, `radioUserToken`, `xp_ab`);
  il nostro ha extra `itspod`. **Test con cookie+token REALI non cambia l'esito.**

## 8. Modifiche fatte in sgcourier.rs in questa sessione (compilano)
- `SgContext` ha nuovo campo `sap: Option<sap::Session>`.
- `open_context`: dopo cloud_info_for, apre sessione SAP con
  `sap::open_platform(&http, setupCert.plist, signSapSetup, Platform::Windows, &sap_headers)`
  dove sap_headers = User-Agent, Accept-Language, X-Apple-Store-Front, X-Apple-Tz,
  X-Token, X-Apple-Cuid, X-Apple-I-MD/-MD-M/-MD-RINFO, Cookie (setup autenticato,
  come il reale). Se fallisce → None (degrado senza firma).
- `base` dict: `signature-generation-capable` = sap.is_some() (true con firma).
- `post_gzip`: se sign && sap → firma `session.sign(body)` + tail 9B → base64 →
  header `X-Apple-ActionSignature`. Body firmato: gzip sul wire di default;
  env `AM_SAP_SIG_BODY=plain` firma il plist non compresso.
- Firma abilitata (sign=true) su: requestCloudLibraryUpdate, updateLibrary,
  checkCloudUpdateStatus, downloadRequests, uploadResponses.
- Env debug aggiunti: `AM_CUID` (override CUID), `AM_COOKIE_FILE`, `AM_TOKEN_FILE`
  (override cookie/token da file), `AM_DUMP_REQ` (dump header richiesta su file —
  usare percorso Windows `C:/...`, NON `/c/...` perché le env non vengono convertite).
- DEBUG DA RIMUOVERE prima del build finale: print `[ctx]`, `[shouldPreFingerprint]`,
  preview risposte.

## 9. TEST ELOGIATI — PROBLEMA APERTO (AGGIORNAMENTO 19 dic 2026)
`requestCloudLibraryUpdate` risponde **status 4030 con retry-in-ms 60000** sempre.

RISPOSTE REALI lette (capture/resp/):
- requestCloudLibraryUpdate → status 0 + url (genius-upload-2/updateLibrary) + update-id.
- checkCloudUpdateStatus → status 0 + session-id + download-requests-url +
  upload-responses-url + work-response-url (uploadCloudWorkResponse).
- getLibraryUpdateResponse → tracks con persistent-id + cloud-id.
- downloadRequests → payload: cloud-id + actions [hash-track] con assets audio
  (hash-type sha256; response-data: size, subType, format mp3, codec 1836082535,
  extension mp3, duration in ms es. 72019).
- uploadResponses → back-off-delay-in-ms, consumed-messages, match-session
  (signature + session-data + certs).

TEST DECISIVI ELOGIATI (tutti danno 4030):
1. Replay ESATTO della richiesta reale: body plain originale (byte-identico dal
   decompresso in all_request_bodies.txt) + X-Apple-ActionSignature reale +
   cookie/token reali → **4030**.
2. Replay con header ATTUALI del client reale (19 dic, estratti via HPACK da
   capture/agent2, salvati in agent2/current_headers.json): cookie completo,
   X-Token, X-Apple-I-MD FRESCO, X-Apple-I-MD-M reale, x-apple-amd → **4030**.
3. Replay con curl_cffi impersonate='chrome' (TLS fingerprint Chrome) → **4030**.

FATTI:
- Il client reale usa HTTP/2 OGGI (ieri HTTP/1.1). Body DATA in chiaro, header HPACK.
- Cookie e X-Token del client reale SONO INVARIATI da ieri (stessa sessione);
  X-Apple-I-MD-M reale invariato (stesso device ADI); solo l'OTP X-Apple-I-MD cambia.
  I NOSTRI ADI (auth_device.json) sono DIVERSI da quelli reali.
- Il client reale OGGI è in playback (MZPlay + HLS da aod.itunes.apple.com,
  account "Member" attivo) e NON sta facendo requestCloudLibraryUpdate (nessun
  upload in corso: quella richiesta serve solo per UPLOAD custom).

CONCLUSIONE: 4030 NON dipende da body, firma SAP, cookie, token, ADI o TLS
fingerprint. È **STATO SERVER** legato all'account/libreria cloud: probabile
update in corso/bloccata (upload di ieri sera non completato) oppure Sync
Libreria non attiva per l'account in questo momento.

PROSSIMO PASSO DECISIVO: far fare requestCloudLibraryUpdate AL CLIENT REALE
(chiedere all'utente di aggiungere un brano custom nell'app ufficiale Apple
Music, oppure verificare che "Libreria sincronizzata" sia attiva) per vedere se
anche lui riceve 4030. Se sì → stato server da sbloccare (attesa scadenza
sessione / cleanup). Se no → differenza nel flusso preliminare da RE.

STRUMENTI AGGIUNTI:
- `run_schannel.py` ora scrive in `capture/agent2` (agent) e `capture/app2` —
  NON più in agent/app per non sovrascrivere le vecchie catture.
- `parse_h2.py` decodifica HTTP/2+HPACK (richiede python hpack, installato).
- `curl_cffi` installato (per test TLS fingerprint).
- Header attuali del client reale in `capture/agent2/current_headers.json`.

TEST ELOGIATI PRECEDENTI (ancora validi): firma SAP gzip/plain, cookie+token
reali, setup SAP autenticato → tutti 4030. shouldPreFingerprint sempre 200.

Ipotesi residue (in ordine):
a) 4030 = stato server (libreria cloud "occupata"/update in corso per quel trove/CUID,
   oppure CUID non allineato) → provare ad attendere >60s e ritentare una sola volta;
   rileggere le RISPOSTE reali in capture/resp/ per vedere update-id e url.
b) la firma SAP non è corretta in qualche dettaglio (MAC key, blob, nonce,
   device_type, o il body da firmare è un altro buffer) → serve RE mirato di
   AMPLibraryAgent (Ghidra, progetto am-re) sulla funzione che costruisce
   X-Apple-ActionSignature, o replay esatto di firma+body reali.
c) serve header addizionale non catturato (body delle catture schannel è spesso vuoto:
   l'hook cattura solo header per alcune richieste).

## 9-bis. SCOPERTA CHIAVE 19 dic 2026 — 4030 = UPDATE GIA' IN CORSO
- Replay FUNZIONANTE (status 0, update-id emesso): body = gzip REALE esatto di oggi
  (capture/agent2/real_request_body.gz) + X-Apple-ActionSignature reale DI IERI
  (ancora valida dopo ~12h) + header attuali del client reale + Content-Encoding gzip
  + TLS Chrome (curl_cffi).
- Test T1 SUBITO DOPO: stesso plain ma gzip diverso (gzip.compress Python) + stessa
  firma reale → 4030.
- IPOTESI UNIFICATA: **4030 = "requestCloudLibraryUpdate gia' in corso per questo
  CUID/sessione; retry-in-ms 60000"**. Il server permite UNA update aperta per CUID:
  chi la tiene aperta "possiede" il CUID, gli altri ricevono 4030. Spiega:
  * i test nostri di ieri a raffica → 4030 (l'upload del client reale di ieri sera
    teneva la update aperta, app non chiuso a meta');
  * i test nostri di oggi prima del replay → 4030 (l'utente stava uploaddando col
    client reale in quel momento);
  * il replay status 0 → la update precedente era finita; il replay ne ha aperta una
    nuova → il test T1 immediatamente dopo → 4030.
- CONSEGUENZA OPERATIVA: NON fare test a raffica. Un test ogni 2-3 minuti, e se un
  test apre una update (status 0) va completata o aspettato il timeout prima di
  ritentare. Il client reale chiusura la update a fine upload.
- DIFF body nostro vs reale (capture/our_req.bin vs agent2/real_request_body.xml):
  DOCTYPE extra nel nostro, ordine num-tracks (reale in ordine alfabetico), library-name
  reale "chris’s Library" (minuscolo, apostrofo U+2019 non escaped) vs nostro
  "Chris&apos;s Library". Da allineare nel geniale body per fedelta', ma non e' la
  causa del 4030 (test con body reale esatto nel nostro client → 4030 per update in
  corso, non per il body).
- PROSSIMO TEST: pausa >90s senza richieste, poi UN SOLO test con upload_real.
  Se status 0 → la nostra implementazione funziona e il problema era la update in
  corso. Se 4030 → attesa più lunga o altra causa.

## 9-ter. SCOPERTA CRITICA 19 dic — LA NOSTRA FIRMA SAP E' SBAGLIATA
Test con resume di una update APERTA (AM_RESUME_UPLOAD_URL/AM_RESUME_UPDATE_ID
aggiunti in upload_track per saltare requestCloudLibraryUpdate):
- updateLibrary (url della update aperta) con NOSTRO client → **status 0, FUNZIONA**
  (la traccia è stata inviata! la update è ora APERTA e in attesa).
- checkCloudUpdateStatus con NOSTRO client → **4030**.
INTERPRETAZIONE: il server VERIFICA la firma SAP (X-Apple-ActionSignature) sul body
GZIP esatto solo surequestCloudLibraryUpdate, checkCloudUpdateStatus (e probabilmente
downloadRequests/uploadResponses); updateLibrary NON la verifica (o differently).
- La nostra implementazione SAP (am_auth::sap) produce firme NON VALIDE → 4030 su
  quelle richieste. updateLibrary passa perché non controlla la firma.
- Prove coerenti: replay firma reale + gzip reale esatto → 0; replay firma reale +
  gzip diverso (stesso plain) → 4030 (firma sul gzip esatto, non sul plain);
  replay firma reale + body plain → 4030; nostro client con body reale + nostra firma
  → 4030 (nostra firma invalida).
- BODY reale checkCloudUpdateStatus estratto: capture/agent2 (0044_out_45.bin),
  update-id alla fine in ordine alfabetico, SENZA DOCTYPE, library-name "chris’s Library".
- STATO ATTUALE: update APERTA (update-id lungo 1797669281851, corto 1a28d70603b,
  url in MASTER precedente) con la nostra traccia inviata. NON completata: il CUID
  resta occupato finché non si completa o scade. PER NON BLOCCARE L'UTENTE: ou
  completarla (serve firma corretta per checkCloudUpdateStatus) ou attendre la scadenza.
PROSSIMO PASSO: correggere la firma SAP. Fonti: RE Ghidra di AMPLibraryAgent.exe
(progetto am-re) oppure implementazione open source del protocollo SAP Apple
(signSapSetup + X-Apple-ActionSignature) da confrontare con crates/am-auth/src/sap.rs.
Un vettore di test open source (nonce+chiave+blob fissi → firma attesa) permetterebbe
di debuggare il nostro sign() offline.

## 9-quater. FIX APPLICATI E STATO DOPO FIX (19 dic 2026)
FIX NEL CODICE (compilano):
1. `sap_tables.rs`: PROFILE_PATTERN da `[0xab,0xcd,0xef]` a `b"abcdef"` (il blob
   reale usa pattern ASCII "abcdef", NON binari ab cd ef).
2. `sap.rs`: Platform::Windows.device_type da 1 a **2** (il blob reale ha be32=2
   a offset 1). Dopo i fix il blob generato è IDENTICO al reale:
   `03 00000002 00000100 6162636465...` len 464 (verificato con sap_probe).
3. `sgcourier.rs wait_for_session`: retry su status 0/4010/4030 invece di fallire
   al primo errore; **rispetta retry-in-ms del server (clamp 1s..90s)** — il server
   risponde 4010 con retry-in-ms 60000 durante l'elaborazione del brano; deadline
   totale 15 min; attempts 120. Aggiunti debug println `[poll]` e `[update]`.
4. `sgcourier.rs upload_track`: env AM_RESUME_UPLOAD_URL/AM_RESUME_UPDATE_ID per
   riprendere una update aperta (saltando requestCloudLibraryUpdate).
5. `post_gzip`: env AM_BODY_FILE per usare un body da file (test A/B).
RISULTATI DOPO FIX:
- requestCloudLibraryUpdate → **status 0** (firma SAP ora valida!).
- updateLibrary → **status 0**.
- checkCloudUpdateStatus → attempt1 status 0 retry 10000, poi **4010 retry 60000**
  ripetuto: il server sta elaborando il brano (hash/fingerprint) e chiede di
  riprovare tra 60s. Il polling ora aspetta 60s come il client reale.
- IL TEST È IN BACKGROUND (process-...-dbcf7d644d3819ee35464ec4) per vedere se la
  sessione si apre dopo i 60s di elaborazione.
NOTE: l'ipotesi 9-bis ("4030 = update in corso") è SUPERATA: dopo il fix del blob
  requestCloudLibraryUpdate funziona anche a test consecutivi → 4030 era DOVUTO
  ALLA FIRMA SAP SBAGLIATA (verifica sul body gzip esatto), non allo stato update.
  updateLibrary non verifica la firma (funzionava anche prima del fix).
PROSSIMO: se la sessione si apre → work loop (hash-track, upload audio) → verifica
  che l'upload completi e il brano appaia nella libreria cloud.

## 9-quinq. RISOLTO! UPLOAD FUNZIONA (19 dic 2026)
**BUG CHIAVE RISOLTO: le DATE nel body plist updateLibrary.**
- `plist_date()` usava `plist::Date::from(time)` con i nanosecondi → la crate plist
  stampava le date CON fractions of second (`2026-12-19T09:21:11.1045084Z`).
  Il formato plist standard (e il client reale) NON ammette fractions:
  `2026-12-19T08:29:55Z`. Il body updateLibrary era NON parsabile dal server →
  updateLibrary rispondeva 0 formalmente ma l'elaborazione falliva →
  checkCloudUpdateStatus dava 4010 all'infinito.
- FIX: troncare i tempi ai secondi interi prima di Value::Date. Verificato:
  plistlib Python parsà il body senza errori, date `...T09:24:16Z`.
- DOPO IL FIX: upload COMPLETATO — requestCloudLibraryUpdate 0, updateLibrary 0,
  checkCloudUpdateStatus 0 immediato (sessione aperta), work loop azione `complete`,
  **cloud-id 182877490 assegnato, status 0**.

ALTRI FIX APPLICATI (tutti utili, alcuni non strettamente necessari):
- `sap.rs`: Platform::Windows.device_type = 2 (blob reale). PROFILE_PATTERN resta
  `[0xab,0xcd,0xef]` (binario — il fix temporaneo a b"abcdef" è stato RIVERTITO:
  l'hex "abcdef" nel dump ingannava; il pattern reale è ab cd ef binari).
- `sgcourier.rs`: wait_for_session retry su 0/4010/4030 rispettando retry-in-ms
  (clamp 1s..90s, deadline 15min); send_library_update rispetta retry-in-ms della
  risposta updateLibrary (5s) come il client reale.
- `persistent_library_id`: legge db-persistent-id da iTunes Library.plist
  (Windows: %USERPROFILE%/Music/iTunes/iTunes Library.plist) in esadecimale 16X;
  override AM_LIBRARY_PERSISTENT_ID; fallback hash CUID.
- `library_name()`: "<utente minuscolo>’s Library" (U+2019) come il reale.
- Rimosso artist-name dal dict traccia (il reale non lo manda).
- Durata brano letta dal container audio (am_audio FileTrackSource) nell'esempio
  upload_real invece della stima filesize/16.
- Debug: macro `dbg!` in sgcourier.rs (stampa solo con AM_DEBUG=1).
- Env di test/override presenti: AM_CUID, AM_COOKIE_FILE, AM_TOKEN_FILE, AM_DUMP_REQ,
  AM_BODY_FILE, AM_SAP_SIG_BODY, AM_RESUME_UPLOAD_URL, AM_RESUME_UPDATE_ID,
  AM_TRACK_PERSISTENT_ID, AM_GAPLESS_DURATION/DELAY/DRAIN/RESYNCH, AM_ALBUM_ID,
  AM_LIBRARY_PERSISTENT_ID.
- Nuovo esempio: `crates/am-auth/examples/sap_sign_file.rs` (firma un file SAP per
  test replay; tail default 010404020100, override con secondo argomento esadecimale).
- Fonti open source scaricate: ipatool PR #55 (implementazione SAP Rust con test
  vector) in scratch/ipatool_sap/, perun RESEARCH.md in scratch/perun_RESEARCH.md.

NOTE SUL PROTOCOLLO (confermate dai replay):
- Il server verifica X-Apple-ActionSignature SUL BODY GZIP ESATTO (gzip diverso con
  stesso plain → 4030; body plain → 4030).
- 4010 = update-id non valido/scaduto O update non elaborata (body malformato).
- 4030 = firma non valida per il body (prima del fix SAP) / update in stato errato.
- checkCloudUpdateStatus con update-id valido + body nostro + firma nostra → sessione
  aperta (verificato con replay: status 0 + session-id).
- Tail envelope SAP: reale di oggi 6 byte `010404020100`, di ieri 9 byte
  `0104040201000dab5e` — entrambi accettati (non critico).

## 10. Prossimi passi alla ripresa
1. Leggere `capture/resp/2593_in_2657.xml` (risposta reale a requestCloudLibraryUpdate),
   `2596_in_2660.xml` (updateLibrary), `2599_in_2663.xml` (checkCloudUpdateStatus),
   `2604_in_2668.xml` (getLibraryUpdateResponse), `2607_in_2671.xml` (downloadRequests),
   `2612_in_2681.xml` e `2615_in_2684.xml` (uploadResponses) → struttura esatta delle
   risposte e azioni server.
2. Riprovare l'upload dopo pause >60s (magari lo stato server si è sbloccato).
3. Se 4030 persiste: RE Ghidra di AMPLibraryAgent.exe sulla firma SAP
   (dump_re_functions.py già in re-am/scripts/) per capire il body esatto da firmare.
4. Collegare UploadStage alla UI (spinner/stato), build release, far provare.
5. Pulizia: rimuovere debug print, env debug opzionali possono restare.

## 11. Comandi utili
Test upload:
```
cd C:/Users/chris/RustroverProjects/apple-music-rust
AM_CUID=4590083d84310c84130ceea0338f590c cargo run -q -p am-cloudsync --example upload_real -- "C:/Users/chris/Downloads/Songs/HOME - Resonance.mp3" "Resonance" "HOME"
```
Session data dir: `%APPDATA%/apple-music-rust/AppleMusicRust/data` (session.json,
auth_device.json, cloud info).
Build: `cargo build --release` (chiudere l'app prima).
Verifica processi residui:
`powershell -NoProfile -Command "Get-CimInstance Win32_Process -Filter \"Name='python.exe'\" | Select-Object ProcessId,CommandLine"`

## 12. Note
- File audio di test: `C:/Users/chris/Downloads/Songs/HOME - Resonance.mp3` e altri in quella dir.
- L'utente ha chiesto che i brani custom uploaded siano trattati come normali
  (playlist cloud + riordino) — da verificare a upload functioning.
- Se il client ufficiale Apple Music viene riaperto dall'utente, il suo traffico
  può interferire con i test: chiudere AMPLibraryAgent/AppleMusic prima dei test.
