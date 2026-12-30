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
1, 2, 3, 4, S, A per le mod (vedi sotto), F5 per rigenerare il livello,
CTRL+F per cercare, TAB per cambiare ordine.
In partita: ESC pausa, INVIO salta l'intro lunga.

Prima di tutto: **Impostazioni → Calibrazione guidata dell'offset**.
Dopo ogni partita, la schermata dei risultati ti dice se anticipi o ritardi
e può correggere l'offset con un clic.

## Ricerca, ordine e nomi dei brani

- **Ricerca**: clic sulla casella o CTRL+F. Trova le parole in qualsiasi ordine tra titolo, autore
  e nome del file, senza badare a maiuscole e accenti. INVIO conferma, ESC cancella.
- **Ordine**: titolo, autore, BPM, durata, stelle (della difficoltà scelta) o più recenti; la freccia
  accanto inverte il verso. La scelta resta salvata. Chi non ha il dato finisce in fondo.
- **Autore e titolo**: se il file si chiama `Autore - Titolo` valgono quelli; altrimenti si leggono
  dai dettagli salvati nel file audio. Un genere davanti (`[House] - ...`) o il numero di traccia
  (`03 - ...`) vengono ignorati.

Livelli e punteggi restano legati al nome del file: se lo rinomini, il brano riparte da zero.

## Mod

Si attivano nella schermata dei brani, con i pulsanti sopra GIOCA o con i tasti
**1, 2, 3, 4, S, A**. Valgono su qualsiasi difficoltà e si possono combinare:
Survival e Auto vanno con tutte, le quattro mod "finger" si escludono tra loro.

| Mod | Effetto | Punti |
|---|---|---|
| 1 Finger (1) | Tutte le note su una corsia, un tasto (SPAZIO) | x0.80 |
| 1 Finger x2 (2) | Una corsia, due tasti (F o J): le ripetizioni si alternano | x0.70 |
| 2 Fingers (3) | Le corsie si fondono in due (F, J) | x0.90 |
| 2 Fingers x2 (4) | Due corsie, due tasti ciascuna: D/F sinistra, J/K destra | x0.80 |
| Survival (S) | Barra della vita: gli errori la svuotano, i colpi a tempo la ricaricano. A zero il brano rallenta fino a fermarsi ed è game over | x1.10 |
| Auto (A) | Il livello si gioca da solo | non salvati |

Con le mod a una o due corsie la distanza comoda tra due note della stessa corsia non conta
(sotto i 66 ms, o 45 ms con le mod x2, due note diventano una):
ciò che prima era su due dita diventa una ripetizione veloce. Accordi e note doppie diventano
una nota sola; le note tenute si accorciano se coprirebbero la nota successiva.
Le stelle nel menu si aggiornano con la mod scelta. Tutti i tasti si cambiano in Impostazioni.

Il game over in Survival non salva il punteggio (12 errori di fila, partendo dalla vita piena).
Moltiplicatori e vita si regolano in cima a `src/mods.rs`.

## Play of the Game

A fine partita il gioco rimette in scena i tuoi ~10 secondi migliori, con i tasti che hai premuto
davvero, la musica, gli effetti e la combo di quel momento. Il momento si sceglie in base a
precisione, combo, drop presi in pieno e traguardi di combo; se subito dopo parte un drop,
il replay comincia dal build-up. INVIO, SPAZIO o un clic lo saltano, e nei risultati
"Rivedi il Play of the Game" (P) lo fa ripartire. In Auto non c'è.

## Statistiche

Dalla schermata dei brani, **Statistiche** mostra l'andamento generale (partite, precisione, combo,
tempo di gioco, voti dei record) e la resa di ogni dito, filtrabili per difficoltà (frecce) e periodo.

- **Dita**: per ciascuno precisione, giudizi, anticipo o ritardo, regolarità, ripetizioni veloci
  (meno di 0,30 s sullo stesso tasto), accordi, prima e seconda metà del brano, note tenute e
  pressioni a vuoto. Clic su un dito per i dettagli.
- **Quale dito**: si deduce dalla posizione dei tasti. Per ogni mano il tasto più interno è l'indice,
  poi medio, anulare e mignolo; SPAZIO è il pollice.
- **Consigli**: guardano le ultime 20 partite e servono circa 300 note per dito. Se cambi l'offset,
  anticipi e ritardi già registrati vengono ricalcolati.

Contano le partite finite e i game over; non contano Auto, i replay e le partite abbandonate.
Le mod x2 entrano solo nei numeri generali: con due dita sullo stesso pulsante non si può sapere
quale ha mancato una nota. I dati stanno in `stats.json`, che al primo avvio parte dai punteggi già
salvati. Regole e soglie dei consigli sono in `src/stats.rs`.

## Brani online

Dalla schermata dei brani, **Brani online** apre il catalogo: per ogni brano mostra licenza,
BPM, durata, peso e stelle delle 5 difficoltà. **Scarica** installa audio e livello già pronto
(con controllo SHA-256 del file). Il catalogo sta nella release `songs` di
[DrIce99/Rhythm-Game--Rust-Port-](https://github.com/DrIce99/Rhythm-Game--Rust-Port-/releases/tag/songs);
l'indirizzo si può cambiare in `settings.json` (`catalog_url`).

Per aggiungere brani:
1. copia il file in `online/sorgenti/` (meglio `.ogg` o `.mp3`)
2. aggiungi una voce in `online/brani.json`:
   ```json
   { "file": "sorgenti/Artista - Titolo.ogg", "artist": "Artista", "title": "Titolo",
     "license": "CC BY 4.0", "license_url": "https://creativecommons.org/licenses/by/4.0/",
     "source_url": "pagina da cui l'hai preso" }
   ```
3. lancia `.\online\pubblica.ps1` (serve [GitHub CLI](https://cli.github.com), `gh auth login`).
   Senza GitHub CLI lo script prepara comunque `online/release/`: trascina quei file
   in una release con tag `songs` dalla pagina web del repo.

Metti in catalogo solo brani tuoi o con licenza che ne permette la ridistribuzione:
CC0, CC BY, CC BY-SA (e anche le varianti NC, visto che il gioco è gratuito), sempre con
autore e licenza compilati. "Free download" da SoundCloud o Hypeddit non basta: permette
di scaricare il brano, non di ridistribuirlo.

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
- **colpi**: ogni attacco reale si cerca a passi di 2 ms in cinque bande separate, così anche due colpi
  a 40 ms restano due note (su corsie diverse). Ogni colpo ha una forza: conta quanto è netto, non dove
  cade nella battuta. Le rullate si riconoscono dalla distanza regolare tra i colpi
- le note seguono il suono reale, non la griglia: si agganciano al battito solo se ci stanno già
  entro 8 ms. Voci, parlato e synth volutamente fuori tempo restano dove sono (una separazione
  armonico/percussiva trova le sillabe anche sotto la batteria)
- le frasi che si ripetono hanno la stessa sequenza di tasti: ogni battuta ha un'impronta
  (ritmo di cassa, rullante, hi-hat e melodia, più le note della melodia anche trasposta) e,
  se ripete una battuta precedente, ne riprende note, tasti e accordi. Una nota si riprende solo
  se anche qui il suono c'è davvero, e i colpi nuovi e chiari si aggiungono; una nota tenuta che
  bloccherebbe il pattern viene accorciata
- pause nei drop, anche brevi (da un terzo di battito): la modalità drop si spegne e riparte da
  sola, annunciata da una sola linea sottile sulla pista. Niente muro di note: quello resta solo
  all'inizio di ogni drop. La velocità delle note non cambia durante la pausa
- drop riconosciuti come "vuoto seguito da botto a piena potenza", più le ripartenze
  forti dentro il drop

**Livelli** (`src/chart.rs`):
- ogni difficoltà ha una soglia: tutti i colpi abbastanza netti diventano note, quindi la densità la
  decide il brano. Easy e Normal hanno anche un budget e restano più vicine al battito; da Hard in su
  c'è solo un tetto per le raffiche. Più due colpi sono vicini, più devono essere netti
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
src/mods.rs      mod (corsie fuse, vita, moltiplicatori)
src/names.rs     autore e titolo dei brani
src/stats.rs     storico, statistiche per dito, consigli
src/online.rs    catalogo online, download e pubblicazione
src/game.rs      partita, giudizio, effetti
src/ui.rs        menu, risultati, impostazioni, calibrazione
src/audio.rs     mixer, orologio, suoni sintetizzati
src/input.rs     tastiera (thread a 1 ms su Windows)
src/gfx.rs       testo, forme, post-effetti
src/decode.rs    lettura file audio
```

I font sono Chakra Petch e Orbitron (licenza SIL OFL, vedi `assets/`).
