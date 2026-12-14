# Servizio di chiavi (`wrapper`)

## Perché serve

FairPlay cifra ogni campione con una chiave che dipende dal **brano**, non solo dal
codec. Il contesto che il decryptor usa (32 KiB di tabelle + stato + registri, in
`am-fairplay`) è diverso per ogni traccia e si ottiene solo da un handshake fatto con
l'implementazione Apple.

L'app include un contesto **preshare**, valido per la chiave fittizia
`skd://itunes.apple.com/P000000000/s1/e1`. Apple assegna quella chiave al **primo
frammento** di ogni brano (i primi ~15 s) e poi passa a una chiave per traccia (`c6`).
Conseguenza misurata:

| Con wrapper | Senza wrapper |
|---|---|
| tutto il brano decifrato correttamente | solo i primi ~15 s corretti, il resto è rumore |

Il PCM del primo frammento decodifica senza errori (ZCR ≈ 0,009, tipico della musica);
dal secondo frammento il decoder rifiuta i frame (`Invalid data found`). La sonda
`--probe` lo segnala con «ATTENZIONE: contesto preshare».

## Come si avvia

Il servizio è un binario Linux che parla con una VM Android; su Windows si usa Docker
Desktop.

```bash
# 1. immagine
git clone https://github.com/WorldObservationLog/wrapper
cd wrapper
docker build --tag wrapper:local .

# 2. login una volta sola (poi si esce con Ctrl-C)
docker run --privileged --rm -it -v ./rootfs/data:/app/rootfs/data \
  --entrypoint ./wrapper wrapper:local -L "utente@example.com:password" -H 0.0.0.0

# 3. avvio, esponendo solo la porta delle chiavi
docker run --privileged -v ./rootfs/data:/app/rootfs/data \
  -p 40020:40020 -e args="-H 0.0.0.0" wrapper:local
```

Poi nell'app: **Account → Servizio di chiavi** = `http://127.0.0.1:40020`, oppure in
`config.toml`:

```toml
[apple_music]
wrapper_url = "http://127.0.0.1:40020"
```

## API usata

`GET {base}/?adamId=<id>&uri=<skd://…>` → JSON con `ctx`, `state` e i registri.

L'app prova prima `{base}/key` (wrapper-lite / manager) e poi `{base}/`, così entrambe
le forme funzionano senza configurazione aggiuntiva.

## Verifica

```bash
apple-music-rust --probe <id> --seconds 20
```

Senza il messaggio «ATTENZIONE», il contesto copre tutto il brano.

## Se non hai Docker

Restano utilizzabili: catalogo, ricerca, preferiti, libreria locale, automix e la
riproduzione dei primi ~15 s di ogni brano. Il resto richiede il servizio.
