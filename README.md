# RHYTHM BLAST (Rust)

Rhythm game che ascolta i tuoi brani e ne ricava da solo i livelli, in 5 difficoltà
come in osu!: **Easy, Normal, Hard, Insane, Expert**.

## Avvio

```
cargo run --release
```

Il primo avvio compila tutto (un paio di minuti), poi parte subito.
In alternativa c'è `RhythmBlast.exe` già pronto nella cartella del progetto.

Brani: mettili in `audio/` (mp3, wav, flac, ogg, m4a) oppure usa **+ Aggiungi brani**.
I livelli vengono creati in automatico in `maps/` (circa 1 secondo a brano).
Da riga di comando: `cargo run --release -- --analyze audio/*.mp3`

## Comandi

| Difficoltà | Tasti (modificabili in Impostazioni) |
|---|---|
| Easy | F, J (anche SPAZIO vale come F) |
| Normal | F, SPAZIO, J |
| Hard, Insane, Expert | D, F, J, K |

Menu: frecce per scegliere brano e difficoltà, INVIO per giocare,
A per la modalità automatica (guardi il livello senza giocarlo), F5 per rigenerarlo.
In partita: ESC pausa, INVIO salta l'intro lunga.

Prima di tutto: **Impostazioni → Calibrazione guidata dell'offset**.
Dopo ogni partita, la schermata dei risultati ti dice se anticipi o ritardi
e può correggere l'offset con un clic.

## Cosa è cambiato rispetto alla versione Python

**Fluidità.** Niente più librosa durante la partita: lo spettro si calcola con una sola FFT
per fotogramma e la grafica gira su GPU (bloom, aberrazione cromatica, onde d'urto in shader).

**Tempo preciso.** L'orologio di gioco nasce dai campioni che la scheda audio
sta davvero suonando (latenza del dispositivo compensata), non da `get_pos()`.
Su Windows i tasti si leggono da un thread dedicato **ogni millisecondo**,
quindi il giudizio non dipende dai fotogrammi al secondo.

**Analisi** (`src/analysis.rs`):
- tempo con precisione di fase di pochi millisecondi; gestisce anche i cambi di tempo
  (il drop di *Too Sweet* passa davvero da 111 a 97 BPM) e le accelerazioni
- griglia per battito: dritta o in terzine, decisa sul brano
- quattro strati separati: cassa, rullante, hi-hat e **melodia/growl**.
  La melodia si riconosce anche dalle note nuove che compaiono e restano,
  così entrano anche voci e synth dall'attacco morbido
- drop riconosciuti come "vuoto seguito da botto a piena potenza", più le ripartenze
  forti dentro il drop

**Livelli** (`src/chart.rs`):
- ogni difficoltà sceglie battuta per battuta gli eventi più importanti, con un budget di note
  che cresce nei drop
- la mappa segue lo strumento che domina la frase (batteria o melodia)
- le frasi che si ripetono nella musica si ripetono anche nelle note
- sulla melodia le note salgono a destra e scendono a sinistra seguendo l'altezza
- note tenute sui suoni lunghi, accordi sui colpi forti, nessun "jack" scomodo
- stelle calcolate col metodo di osu!mania

**Drop e soddisfazione.**
- Nel build-up il mondo si spegne e si stringe, l'energia viene risucchiata verso il centro e c'è il conto alla rovescia 3-2-1.
- Al drop: botto, lampo, onda d'urto, scritta DROP e note più veloci.
- Il drop è annunciato da un portale dorato sulla pista e si apre con un "muro" di note su tutte le corsie. Se lo prendi tutto ottieni un bonus.
- Le linee dei battiti scorrono insieme alle note, così vedi il ritmo.
- La barra FLOW sale se vai a tempo e accende tutto: bordi, raggi, scintille, bloom.
- Se sbagli, la musica si ovatta per un attimo (si può disattivare).

## Struttura

```
src/main.rs      avvio e schermate
src/analysis.rs  analisi musicale
src/chart.rs     generatore dei livelli e stelle
src/game.rs      partita, giudizio, effetti
src/ui.rs        menu, risultati, impostazioni, calibrazione
src/audio.rs     mixer, orologio, suoni sintetizzati
src/input.rs     tastiera (thread a 1 ms su Windows)
src/gfx.rs       testo, forme, post-effetti
src/decode.rs    lettura file audio
```

I font sono Chakra Petch e Orbitron (licenza SIL OFL, vedi `assets/`).
