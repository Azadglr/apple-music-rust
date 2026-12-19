# SALVATAGGIO SESSIONE — 19 dicembre 2026

**Leggere QUESTO file per riprendere.** Contiene tutto ciò che è stato scoperto e fatto in
questa sessione sul client `apple-music-rust` (upload brani custom su server Apple Music).

---

## 1. Obiettivo e vincoli (inalterati)

- Client Apple Music **cross-platform (Windows + Linux)** in Rust che uploada brani custom
  sui server Apple come il client ufficiale (niente matching; i brani custom devono essere
  trattabili come brani normali: playlist cloud, riordino).
- Vincoli utente: risposta in **italiano**, andare dritti al punto, **non chiedere conferma
  per ogni comando**, funzionamento anche su **Linux** (nothing Windows-only).

## 2. BLOCCANTE ATTUALE: account Apple disabilitato

Durante il login store Windows completo l'account ha ricevuto da Apple:

```
Your account is disabled. [failure=- errorCode=- action=OpenURL status=-]
```

- Il login store (`--login-password`) fallisce; il renewal PET (`library_probe --refresh`)
  fallisce con `MZFinance.BadLogin.Windows`.
- L'utente ha provato a sbloccare l'account su appleid.apple.com ma il sito risponde
  "Impossibile completare la richiesta... Riprova più tardi".
- **Azione richiesta all'utente**: riprovare più tardi su appleid.apple.com / iforgot.apple.com
  per riattivare l'account. Finché l'account è disabilitato NON si può ottenere una sessione
  store fresca con tutti i cookie.

## 3. Scoperte tecniche di questa sessione

### 3.1 Fingerprint reale catturato
- File: `capture/agent2/0088_out_95.bin` — **2112 byte** esatti, è il body del PUT fingerprint.
- MD5 = `0DCA296128620D1F0CB3E411D407778E` (coincide con l'hash-value dichiarato nel report reale).
- Header (48 byte): magic `80 25 fe ca` (LE = 0xCAFE2580) a offset 0; payload-len (u32 LE) =
  2064 a offset 8; flag `10 60 00 43` a offset 12; altri campi a offset 4, 28, 40, 44.
- Payload = 2064 byte = 172 entry da 12 byte (~10.7 secondi d'audio).

### 3.2 File del brano reale identificato
- `C:/Users/chris/Downloads/Songs/POV Escuchas música sad en Brasil 🇧🇷.mp3`
- size = 428546 byte e duration = 10710 ms — **coincidenti** col capture reale
  (assets.audio.size=428546, response-data.duration=10710).
- Nota: lo SHA256 del file locale NON coincide con l'hash del capture (6EA30B08...): l'hash
  del server è probabilmente calcolato sul content audio decodificato, non sul file raw.

### 3.3 Flusso work-loop reale (client ufficiale AMPLibraryAgent 1.7.3)
Request HTTP/1.1 in ordine (da `capture/agent2/`):
1. `GET /bag` @ init.push.apple.com
2. `POST /v1/signSapSetup` @ fpinit.itunes.apple.com (SAP)
3. `POST /SGCourier/shouldPreFingerprint/?dsid=...` @ genius-3
   →.response reale content iono `url` (di updateLibrary), `cuid`, `update-id`.
   → Nel NOSTRO client la.response è `{should-pre-fingerprint:false}` (sessione diversa).
4. `POST /WebObjects/UCGovernor.woa/wa/requestCloudLibraryUpdate` @ genius-3
5. `POST /updateLibrary/?cuid=...&update-id=...&sims-are-optional=true&cloud-incremental-update=true` @ genius-upload-2
6. `POST /WebObjects/UCGovernor.woa/wa/checkCloudUpdateStatus` @ genius-3
7. `POST /getLibraryUpdateResponse/?cuid=...&update-id=...&xtra-fields=true&cddb-fingerprint=false` @ genius-download-2
8. `POST /SGCourier/downloadRequests/` @ genius-download-2 → action `hash-track`
9. `POST /SGCourier/uploadResponses/` → action `prepare-fingerprint`
10. `POST /SGCourier/uploadResponses/` → action `upload-fingerprint` **con `upload-info`**
    (operations[0].endpoint = URL presigned AWS SigV4 su `store-037.blobstore.apple.com`)
11. `PUT /sq-mq-us-037-000004/...` @ store-037.blobstore.apple.com (PUT fingerprint, 2112 byte)
    → risposta `200 OK Server: dlb/1.0.2`
12. polling (risposte `daiquiri/5` vuote) → report `upload-fingerprint` (response-code=200)
13. `POST /SGCourier/uploadResponses/` → action `prepare-track` (match-state diventa 5)
14. `PUT /sq-mq-us-035-000001/.../audio` @ store-035.blobstore.apple.com (PUT audio)

Report reali (body gzip plist) in `capture/agent2/`:
- `0056_out_61.bin` hash-track (match-state 13)
- `0075_out_82.bin` prepare-fingerprint (file-size=2112, hash-value md5, response-data con token)
- `0094_out_103.bin` upload-fingerprint (response-code=200, response-data reinviato)
- `0099_out_110.bin` prepare-track (match-state 5, response-data con token audio)
- `0132_out_145.bin` upload-track (assets.audio.response-code=200)

Struttura body work-loop: dict con auto-update, cuid, itunes-*, library-name, machine-name,
match-state (13 per hash/prepare-fingerprint/upload-fingerprint; 5 per prepare-track/upload-track),
payload=[{cloud-id, actions=[{action, ... , response-data}]}], protocol-version, session-id,
signature-generation-capable=true, troveid, work-in-progress.

### 3.4 Cookie: il NOSTRO client ne manca 4
Confronto cookie della request `uploadResponses` reale vs nostra:
- **Nel REALE ma non nel NOSTRO**: `xp_ab`, `cmrc_shld_mk_ck`, `amia-17086582229`, `dcloc`.
- Entrambi hanno `X-Apple-ActionSignature`.
Ipotesi: il server potrebbe richiederli per proceed oltre upload-fingerprint (NON confermato).

### 3.5 Hook Frida rompe l'upload del client ufficiale
- Con hook Frida attivo su Schannel/SspiCli, il client ufficiale mette i brani in **Waiting**
  (upload non parte).
- **Senza hook** il client ufficiale completa l'upload (**Uploaded**, riproducibile su iOS).
- Conclusione: NON hookare il client ufficiale durante i test di upload; per catturare il
  traffico serve un metodo non intrusivo (Npcap è installato; SSLKEYLOGFILE/pcap non ancora tentati).

### 3.6 Moduli e librerie del client ufficiale
- Il client usa stack **Chromium** (cache Chromium in Roaming/Apple Music/Cache) + HTTP/2.
- `CoreFP.dll` = engine **FairPlay SAP** (NON fingerprint audio); export obfuscati.
- Il matching audio usa **Gracenote Match** (plist: `Gracenote Match Registered User ID`).
- EncryptMessage/DecryptMessage sono in **SspiCli.dll** (non schannel.dll).

## 4. Bug corretti nel client Rust (crates/am-cloudsync/src/sgcourier.rs)

1. `should_pre_fingerprint` scartava il risultato e non decomprimeva la response gzip.
   Ora restituisce `Option<String>` (l'URL di updateLibrary) e decomprime il gzip.
   In `upload_track` l'URL di shouldPreFingerprint è usato per updateLibrary (fallback:
   request_cloud_library_update). Helper `query_param` aggiunta.
2. Work-loop si fermava dopo `round > 2` senza lavoro → ora `round > 40` (polling lungo).
3. Aggiunta `sleep(8s)` dopo ogni `execute_presigned` (PUT fingerprint/audio) per dare tempo
   al server di elaborare il PUT prima dell'invio del report.
4. Override fingerprint per test: variabile `AM_FP_FILE` (legge il blob fingerprint da file
   inve0 di `synthetic_fingerprint`).
5. Nota: la macro `dbg!` del progetto stampa SOLO se la variabile d'ambiente `AM_DEBUG` è
   impostata. Usare `AM_DEBUG=1` per vedere i log.

## 5. Bug ANCORA APERTO

Il server **non manda `prepare-track`** dopo `upload-fingerprint`, nemmeno:
- con il file e il fingerprint **reali** (POV + 0088_out_95.bin),
- con polling lungo (39 downloadRequests),
- con sleep dopo il PUT.

Poi il client va in `getLibraryUpdateResponse` che risponde **status 4001** e si dichiara
"completato" (l'audio NON viene uploaddato).

Verificato: il report di upload-fingerprint del nostro client è **strutturale identico** a
quello reale (stesse chiavi); il PUT fingerprint ha response-code 200.

Ipotesi rimaste:
- Ordine del work-loop: il reale fa **polling DOPO il PUT e PRIMA di inviare il report**;
  il nostro invia il report subito dopo il PUT.
- Sessione/cuid: il nostro cuid cambia a ogni esecuzione (il reale è persistente 4590083d...).
- Il server verifica il fingerprint uploadato e lo rifiuta (forse deve essere generato fresh
  da Gracenote per la sessione corrente).
- Cookie mancanti (amia, cmrc_shld_mk_ck, xp_ab, dcloc) richiesti dal server.

## 6. File e path importanti

- Progetto: `C:\Users\chris\RustroverProjects\apple-music-rust`
- Scratch/catture: `C:\Users\chris\.vibe\scratch\a40f8703-6d1d-4fce-b2c6-9ddc611bd03d\`
  - `capture/agent2/` — capture REALI del client ufficiale (work loop, PUT, fingerprint)
  - `our_dump*/` — dump delle nostre request/response dei test
  - `MASTER-SALVATAGGIO.md` — salvataggio della sessione precedente (18 dic)
- Sessione app: `%APPDATA%/apple-music-rust/AppleMusicRust/data/`
  (`session.json`, `identity.json`, `auth_device.json`, `store_device.json`, `library.sqlite`)
- iTunes Library.plist: `C:/Users/chris/Music/iTunes/iTunes Library.plist`
  (db-persistent-id = 3610317394202505243 = 0x321A6C8AAFDAB01B)

## 7. Comandi utili

Test upload work-loop (CLI, con dump e debug):
```
cd C:/Users/chris/RustroverProjects/apple-music-rust
cargo build -p am-cloudsync --example upload_real
AM_DEBUG=1 AM_DUMP_DIR=<dir> AM_FP_FILE=<fingerprint.bin> \
  ./target/debug/examples/upload_real.exe "<file.mp3>" "<titolo>" "<artista>"
```

Login store Windows completo (INTERATTIVO — l'utente inserisce password e 2FA):
```
./target/release/apple-music-rust.exe --login-password --email <apple-id>
```
Password aussi via variabile d'ambiente `AM_PASSWORD`.

Refresh sessione store (fallisce se account disabilitato):
```
./target/debug/examples/library_probe.exe <data>/store_device.json <data>/session.json --refresh
```

## 8. Prossimi passi suggeriti

1. **User**: riattivare l'account Apple sul sito Apple (blocker per il login store).
2. Investigare l'ordine del work-loop: polling DOPO il PUT e PRIMA dell'invio del report
   (come nel reale), inve0 di report immediato.
3. Rendere il cuid/sessione persistente tra le esecuzioni.
4. Verificare se i cookie mancanti (amia, cmrc_shld_mk_ck, xp_ab, dcloc) sono richiesti dal
   server per proceed oltre upload-fingerprint.
5. Lungo termine (goal Linux): reverse dell'algoritmo fingerprint Gracenote per generarlo
   nativamente in Rust.
