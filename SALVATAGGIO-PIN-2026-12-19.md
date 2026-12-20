# Playlist e pin nativi Apple — documentazione di ripresa

Data: 2026-12-19
Repository: `C:/Users/chris/RustroverProjects/apple-music-rust`
Stato dei file: modifiche locali non committate; nessun push effettuato.

## Obiettivo

Implementare in modo nativo la sincronizzazione dei pin delle playlist con i client ufficiali Apple, invece di affidarsi soltanto alle API REST del web player. Le operazioni devono essere condivise con iOS, Windows/macOS e con il client di questo repository, senza introdurre dipendenze specifiche di Windows.

## Esito verificato

Il protocollo DAAP nativo è stato implementato e testato live per:

- pin/append di una playlist;
- unpin/delete;
- move dopo un altro pin (`ajli`);
- move in cima (`ajpt=1`);
- rimozione di un pin originato da REST e poi sincronizzato in DAAP;
- delete idempotente su una playlist già non pinnata.

Il test live è stato fatto sulla playlist **TikTok Songs** (`p.B0A8vrlcxkmKlEM`, `miid=256001025`). Al termine la playlist è di nuovo non pinnata. I pin rimanenti sono 🎵 e 🔊.

La propagazione su **iOS è stata confermata dall'utente**: pin, unpin e riordino si aggiornano anche lì, incluso l'aggiornamento istantaneo.

## Protocollo nativo

Base DAAP:

```text
https://librarydaap.itunes.apple.com/WebObjects/MZDaap.woa/daap
```

Endpoint usati:

```text
POST /update
POST /databases/1/containers
POST /databases/1/pins
POST /databases/1/edit
```

Le letture usano il form `session-id=0`, `revision-number=1`, `delta=0`; `/pins` usa anche `type=music` e `meta=all`. Il client riusa la sessione store, ADI e SAP già presenti in `am-cloudsync`.

### Mappatura degli identificatori

Nella risposta `/containers`, per ogni playlist:

- `ulid` è l'ID REST, per esempio `p.B0A8vrlcxkmKlEM`;
- `miid` è l'ID numerico cloud usato negli edit DMAP;
- `mper` è il persistent ID a 64 bit;
- `minm` è il nome.

Per TikTok Songs: `ulid=p.B0A8vrlcxkmKlEM`, `miid=256001025`.

### Envelope degli edit

I body reali catturati dal client ufficiale hanno questa struttura:

```text
ajne
├── mstc: timestamp Unix a 32 bit
├── mlid: 0 nei body catturati
├── musr: revision DAAP corrente
└── mbcl
    └── una o più operazioni pin
```

Nei body reali non sono comparsi `ajFA`, `ajFL` o `ajFF`. Il writer statico ufficiale può emettere flag condizionati in altri percorsi, ma il percorso pin catturato non li include.

Operazioni nel tracker `mbcl`:

| Operazione | Tag | Campi |
|---|---|---|
| append/pin | `ajna` | `miid`, `mikd=1`, `ajlp`, `ajtp=3` |
| unpin/delete | `ajnd` | `miid`, `mikd=1` |
| move | `ajnm` | `miid`, `mikd=1`, `ajlp`, poi `ajpt=1` oppure `ajli` |
| action update | `ajpn` | layout supportato dal writer, non catturato live in questo test |

`ajlp` è il location UUID. Per append e per **ogni move** il client ufficiale genera un UUID nuovo. Non riusare il `positionUUID` letto dallo snapshot per un move: il server può rispondere con successo ma ignorare l'operazione.

Per il move:

- in cima: `ajpt=1` e nessun `ajli`;
- dopo un altro pin: `ajli` contiene il location UUID attuale del pin precedente.

La risposta attesa è `ajns` con `mstt=200`; dopo la scrittura il client rilegge lo snapshot DAAP.

## Bug trovato e corretto

Il primo move live del client Rust ha restituito successo HTTP ma non ha cambiato revision né ordine. La causa era l'uso del vecchio `positionUUID` nel campo `ajlp`.

Le catture native hanno mostrato che ogni move usa un nuovo UUID. Esempio reale:

```text
ajnm
├── miid = 256001025
├── mikd = 1
├── ajlp = C510DD9C-D7B5-4029-8F66-12B96C77041F  // nuovo UUID
└── ajli = 9484AC4F-0B60-4D0A-899B-07307424458A  // pin precedente
```

La correzione è applicata in:

- `PinEdit::move_to_top_fresh`;
- `PinEdit::move_after_fresh`;
- `Catalog::move_apple_pin_native`;
- esempio `daap_write_probe`.

## Comportamento REST ↔ DAAP

È stato verificato che un pin creato con REST può comparire anche in DAAP dopo qualche secondo, con `ajtp/action=1` (`play`). L'unpin nativo `ajnd` lo rimuove anche da REST.

Un secondo `ajnd` sulla stessa playlist, già non pinnata, è stato accettato senza cambiare la revision: il delete è idempotente. Per questo `Catalog::unpin_apple_playlist_native` invia l'edit anche quando lo snapshot DAAP non contiene il pin, invece di fare un early return.

Le osservazioni precedenti secondo cui i pin REST non passano mai ai client nativi non sono più valide come regola generale.

## Implementazione nel repository

File principali:

- `crates/am-cloudsync/src/daap.rs`: parser/writer DMAP, snapshot, probe e operazioni pin;
- `crates/am-cloudsync/src/sap.rs`: firma SAP per le richieste;
- `crates/am-cloudsync/src/upload.rs`: riuso della connessione cloud;
- `crates/am-catalog/src/lib.rs`: metodi nativi per pin, unpin e move;
- `crates/am-ui/src/playlist_edit.rs`: la UI adotta la lista pin restituita dal server;
- `crates/am-ui/src/lib.rs`: lettura preferenziale dei pin DAAP, con fallback REST solo in lettura;
- `crates/am-ui/src/glass/shell.rs`: spinner della playlist nella sidebar durante l'operazione pin;
- `crates/am-ui/src/widgets.rs`: riuso dell'animazione ad arco dell'upload;
- `crates/am-cloudsync/examples/daap_probe.rs`: probe read-only;
- `crates/am-cloudsync/examples/daap_snapshot.rs`: snapshot tipizzato;
- `crates/am-cloudsync/examples/daap_write_probe.rs`: test espliciti degli edit.

I metodi nativi di mutazione restituiscono ora la lista pin riletta dopo la scrittura. La UI non simula più il movimento con il vecchio UUID.

Durante pin, unpin o move, la sidebar mostra lo stesso spinner ad arco dell'upload dei brani al posto dell'icona della playlist. Lo stato è seguito per playlist, impedisce operazioni duplicate sulla stessa riga e viene rimosso al ricevimento del risultato, anche in caso di errore.

## Verifiche eseguite

Comandi completati con esito positivo:

```text
cargo test -p am-cloudsync daap -- --nocapture
cargo test --workspace
cargo check -p am-cloudsync -p am-catalog -p am-ui
cargo check -p am-cloudsync --examples
cargo build --workspace
```

I test DAAP sono 6 e includono fixture byte-per-byte dei body reali di append, delete e dei due move. Resta un avviso preesistente in `crates/am-cloudsync/src/sgcourier.rs:1197` (`unused_mut`).

Sequenza live principale:

1. append TikTok Songs con UUID `44A33198-98E1-4704-93B6-7F243E321241`: revision `20002089`, 3 pin;
2. move dopo 🔊 con UUID nuovo `72583DBC-884D-4C9E-BBE4-696046B9EF36`: revision `20002093`;
3. move in cima con UUID nuovo `69084AA5-1C91-4289-AD31-E5B54226C706`: revision `20002094`, ordine TikTok Songs, 🎵, 🔊;
4. unpin: revision `20002095`, 2 pin;
5. test REST: creazione `202`, DAAP con action `1` e UUID `4cfa5435-10d0-40f1-b15b-429fee5564ef`, revision `20002096`;
6. unpin nativo: revision `20002097`, 2 pin; REST mostra solo 🎵 e 🔊;
7. secondo unpin idempotente: revision invariata.

## Catture e probe

I file grezzi e il report sono nello scratch:

```text
C:/Users/chris/.vibe/scratch/a40f8703-6d1d-4fce-b2c6-9ddc611bd03d/native-pin-capture-live3/
C:/Users/chris/.vibe/scratch/a40f8703-6d1d-4fce-b2c6-9ddc611bd03d/native-pin-capture-live4/
C:/Users/chris/.vibe/scratch/a40f8703-6d1d-4fce-b2c6-9ddc611bd03d/daap-native-capture-report.txt
```

Le catture non contengono credenziali da committare. Non includere `session.json`, token o cookie nella documentazione o nel repository.

## Prossimi passi

1. Provare visivamente il nuovo spinner nella sidebar con l’app già aperta con la nuova build.
2. Eseguire un build Linux: il nuovo modulo non usa API Windows specifiche, ma il test Linux non è ancora stato fatto.
3. Solo dopo questi controlli valutare commit e push, se richiesto esplicitamente.
