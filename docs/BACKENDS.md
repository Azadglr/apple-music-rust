# Backend audio

## Windows

| Modalità | Implementazione | Bit-perfect |
|---|---|---|
| Condivisa | `cpal` → WASAPI shared | no, il mixer di sistema converte sempre |
| Esclusiva | `IAudioClient` diretto, event-driven | sì, se il dispositivo accetta il formato |

Note operative:

- `IAudioClient::Initialize` riceve il formato della **sorgente**. Se il dispositivo lo
  rifiuta, l'apertura fallisce e il motore degrada a condiviso (se `exclusive_fallback`).
- Il buffer è espresso in frame e convertito in unità di 100 ns.
- Il thread di render possiede le interfacce COM e chiude l'evento alla caduta.
- Con `24-bit` si usa un contenitore a 32 bit e `wValidBitsPerSample = 24`, il modo
  documentato per passare 24 bit a WASAPI.
- `AUDCLNT_E_DEVICE_IN_USE` è mappato su `DeviceBusy` e riportato in chiaro: non viene
  ritentato in silenzio perché di solito c'è un'altra app in esclusiva.

## Linux

| Modalità | Implementazione | Bit-perfect |
|---|---|---|
| Condivisa | `cpal` → default (PipeWire/PulseAudio) | no |
| Diretta | ALSA `hw:CARD=…` | sì, se il DAC accetta il formato |

Note operative:

- `hw:` bypassa il plug layer: nessun `plughw`, nessuna conversione implicita.
- `set_rate` usa `ValueOr::Nearest` solo come ripiego; il rate effettivo viene riletto
  da `hw_params_current` e riportato. Se il DAC lo arrotonda, la diagnostica lo mostra.
- Un `EPIPE` (underrun) viene recuperato con `snd_pcm_prepare`, non ignorato.
- Con PipeWire attivo ma senza `pipewire-alsa` il nodo `hw:` può essere occupato: è la
  stessa limitazione di qualunque player in esclusiva, documentata e non aggirata.

### PipeWire

PipeWire espone i dispositivi via ALSA. L'app li enumera tramite le card ALSA e apre il
nodo hardware quando è selezionata la modalità esclusiva. Non esiste un percorso
PipeWire nativo: è una scelta consapevole, perché il valore aggiunto sarebbe
l'integrazione del grafo, non il formato.

## Altri sistemi

Solo condiviso via `cpal`. La modalità esclusiva restituisce `NoExclusiveBackend`.

## Come si legge la diagnostica

`SinkCaps` dichiara tre cose: se il formato coincide, se il percorso è intatto e se
l'accesso è esclusivo. `bit_perfect()` richiede tutte e tre. Un sink condiviso con
formato identico resta **non** bit-perfect: è la differenza che molti player sbagliano.
