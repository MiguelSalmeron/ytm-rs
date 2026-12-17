# Licencias y origen de los assets

Regla del kit: solo assets **CC0** o de **dominio público (PD)**, más dibujos originales hechos para este kit. No se usó ningún archivo CC BY ni CC BY-SA, ni `papel-viejo-textura`.

## Reemplazos por licencia

| Asset excluido | Licencia original | Qué se usa en su lugar |
|---|---|---|
| `fondos/pergamino-alta-res.jpg` | CC BY 2.0 (Tim Jones) | Hojas de pergamino generadas (`hoja_marco_portada_02`, `hoja_pergamino_*`) con la trama del escaneo PD del Williams Paper Museum + fibra CC0 de ambientCG. |
| `fondos/pergamino-textura.jpg` | CC BY 2.0 (Caleb Kimbrough) | Igual que arriba. |
| `fondos/papel-rasgado-textura` | CC BY / CC BY-SA | No se usa. Los bordes con barbas (`deckle`) de las hojas son procedurales (ruido generado por código). |
| `fondos/filigrana-flor-de-lis-1787.jpg` | CC BY-SA 4.0 (Rosser1954) | No se usa. La filigrana del kit es `filigrana_corno.png`, un dibujo vectorial original (corno de caza con cruz, dentro de un círculo). |
| `fondos/papel-viejo-textura.jpg` | PD en Commons, pero autor "leonardoai" (posible imagen generada) | No se usa, por pedido. |

## Capas (`layers/`)

| Archivo | Origen | Licencia | Uso |
|---|---|---|---|
| `papel_base_mosaico.png` | Trama de líneas verjuradas extraída de `fondos/derivado-marfil-verjurado-trama-reforzada-02.png` ← [Laid watermark, Robert C. Williams Paper Museum, DSC00498](https://commons.wikimedia.org/wiki/File:Laid_watermark_-_Robert_C._Williams_Paper_Museum_-_DSC00498.JPG) (Daderot); fibra de [ambientCG Paper006](https://ambientcg.com/a/Paper006) (Lennart Demes). Hecho periódico por remuestreo para que se repita sin costuras. 1024×1024. | PD + CC0 | Fondo de todas las tarjetas (`fit: tile`) |
| `hoja_crema_vertical.png`, `hoja_crema_horizontal.png`, `hoja_crema_apaisada.png` | Hojas crema con barbas, generadas con el mismo papel (PD + CC0) y borde procedural | PD + CC0 (procedural) | Hojas de notas y tablas |
| `hoja_pergamino_nota.png`, `hoja_pergamino_tira.png` | Hojas pergamino, mismo proceso | PD + CC0 (procedural) | Hojas de pergamino |
| `hoja_marco_portada_02.png` | Hoja cuadrada de pergamino, mismo proceso | PD + CC0 (procedural) | Marco de la portada (02) |
| `mascara_portada_02.png` | Máscara procedural (rectángulo redondeado, radio 6) | Original | Recorte de la portada (02) |
| `medallon_artista_03.png` | Dibujo SVG original (aro doble de tinta) | Original | Marco del medallón (03) |
| `mascara_medallon_artista_03.png` | Círculo blanco sobre alfa, procedural | Original | Recorte de la foto del artista (03) |
| `mascara_perfil.png` | Círculo blanco sobre alfa, procedural | Original | Foto de perfil (10) y retrato opcional en la etiqueta (03) |
| `mascara_miniatura_top5.png` | Rectángulo redondeado blanco sobre alfa, procedural | Original | Miniaturas del top 5 (04) y portadas de playlist (09) |
| `ornamento_fleuron_groenland_03.png` | [Beschryving van Oud-Groenland fleuron 03](https://commons.wikimedia.org/wiki/File:Beschryving_van_Oud-Groenland_fleuron_03.png), recoloreado a tinta | PD | Ornamento extra (no lo usa ningún layout) |
| `ornamento_fleuron_groenland_06.png` | [Beschryving van Oud-Groenland fleuron 06](https://commons.wikimedia.org/wiki/File:Beschryving_van_Oud-Groenland_fleuron_06.png), recoloreado a tinta | PD | Fleuron del cierre (10) |
| `ornamento_rosa_vientos.png` | [Bowditch 1916, rosa de los vientos](https://commons.wikimedia.org/wiki/File:Bowditch1916p15CompassRose.png) (U.S. Hydrographic Office), fondo quitado, sepia | PD | Ornamento en laptop 09 y 10 |
| `sello_timbre.png` | Dibujo SVG original; máscara blanca para teñir con el acento | Original | Sello (01, 10) |
| `sello_rayos.png` | Dibujo SVG original; se tiñe ocre | Original | Rayos del sello, solo periodo año |
| `vinyl_ejes.png` (+ `_accent`) | Dibujo SVG original | Original | Vinilo con ejes (01, 08) |
| `vinyl_simple.png` (+ `_accent`) | Dibujo SVG original | Original | Vinilo (02) |
| `vinyl_artista.png` (+ `_accent`) | Dibujo SVG original | Original | Vinilo (03) |
| `vinyl_2025.png` | Dibujo SVG original, versión sepia | Original | Vinilo 2025 (08) |
| `cassette.png` (+ `_accent`) | Dibujo SVG original | Original | Cassette (05) |
| `cassette_mixtape.png` (+ `_accent`), `cassette_mixtape_sepia.png` | Dibujo SVG original | Original | Cassettes de playlists (09) |
| `monocordio.png` (+ `_accent`) | Dibujo SVG original | Original | Monocordio (06) |
| `pentagrama.png` (+ `_accent`) | Dibujo SVG original | Original | Pentagrama (07) |
| `anillo_ocre.png`, `anillo_mascara.png` | Dibujo SVG original (óvalo a mano) | Original | Óvalo alrededor de la cifra (07). `anillo_mascara` es la versión en máscara, extra. |
| `flecha.png` | Dibujo SVG original; máscara blanca para teñir sanguina | Original | Flecha entre discos (08 portrait) |
| `filigrana_corno.png` | Dibujo SVG original | Original | Marca de agua de todas las tarjetas |
| `vinyl_ejes_sepia.png` | `vinyl_ejes` + su capa de acento, recoloreados a sepia `#6E5D4F` | Original | Vinilo de apoyo de la 01 portrait |
| `lamina_leonardo_anatomia.png` | Extracción de tinta de [Leonardo, hoja anatómica con notas](https://commons.wikimedia.org/wiki/File:Leonardo_da_Vinci,_Manuskriptblatt_mit_anatomischen_Zeichnungen_und_Notizen.jpg) | PD | Lámina (06) |
| `lamina_leonardo_viola_organista.png` | Extracción de tinta de [Leonardo, Ms. H 45v](https://commons.wikimedia.org/wiki/File:Leonardo_da_Vinci_-_Ms._H_45v.jpg) | PD | Lámina (07) |
| `lamina_petrucci_pentagrama.png` | Recorte de la extracción de tinta de [Petrucci, Odhecaton 1504, pág. 34](https://commons.wikimedia.org/wiki/File:Harmonice_musices_-_Odhecaton_-_A_-_Au_colophon_-_Impssum_Venetiis_per_octavianum_Petrutium_forosemp(ro)nien_-_sem_1504_die_25_maij_-_Marque_de_Petrucci_-_btv1b55007217d_(034_of_208).jpg) | PD | Índice musical (04) |

Las láminas de Leonardo y Petrucci conservan la escritura a mano del original (parte de la obra histórica); no llevan texto de interfaz quemado.

## Fuentes (`fonts/`)

| Archivos | Origen | Licencia |
|---|---|---|
| `CormorantGaramond-Regular/Italic/Medium/MediumItalic/SemiBold.ttf` | Cormorant Garamond (Christian Thalmann). Instancias estáticas sacadas de la versión variable con `fontTools varLib.instancer` (wght 400/500/600) y recortadas al repertorio latino. | SIL OFL 1.1 (`OFL-cormorantgaramond.txt`) |
| `CormorantSC-Regular/SemiBold.ttf` | Cormorant SC (Christian Thalmann), estáticas oficiales, recortadas al repertorio latino | SIL OFL 1.1 (`OFL-cormorantsc.txt`) |
| `SourceSans3-Regular/SemiBold.ttf` | Source Sans 3 (Adobe). Instancias estáticas de la variable (wght 400/600), recortadas al repertorio latino. | SIL OFL 1.1 (`OFL-sourcesans3.txt`) |

Medium y MediumItalic se incluyen porque la propuesta usa peso 500 en algunos títulos.

## Logos

| Archivo | Origen | Licencia | Uso |
|---|---|---|---|
| `layers/logo_mimusic.png` | Isotipo oficial MIMUSIC «Pulso Mi», del SVG maestro `assets/icon/variants/mimusic.svg` del repo `MiguelSalmeron/ytm-rs` (commit «Branding: Pulso Mi logo with SVG master and size variants», 12 dic 2026). Rasterizado y pasado a monocromo tinta `#2C221E`, con anillos y play calados. No se redibujó. | Marca propia de MIMUSIC (Miguel Salmerón) | `header_logo` y `footer_logo` |

El wordmark «MIMUSIC» sigue siendo texto en Cormorant SC. En Google Drive, «01 - Branding y Logos» no tiene ningún archivo de MIMUSIC.

En la v2, las dos láminas de Leonardo tienen el alfa reforzado para mejorar el contraste; el dibujo es el mismo.
