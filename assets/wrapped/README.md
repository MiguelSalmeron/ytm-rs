# MIMUSIC · Wrapped estilo códice — kit para la app (egui)

Kit de implementación de la propuesta aprobada `briefs/mimusic-wrapped-codice.pdf`. Pensado para que Hopper lo arme en egui (Rust). Nada de esto está publicado.

## Índice

| Ruta | Contenido |
|---|---|
| `layers/` | 42 PNG RGBA recortados al contenido, sin texto de interfaz quemado: papel base en mosaico, hojas, marcos, máscaras, ornamentos e ilustraciones. |
| `layouts/NN-nombre.json` | Un layout por tarjeta (01–10), con bloques `portrait` (1080×1920) y `landscape` (1920×1080). |
| `layouts/schema.md` | Explicación de los campos de los layouts. |
| `layouts/NN-nombre-preview.png` | Vista previa de cada layout (portrait a la izquierda, landscape a la derecha) con los rectángulos dibujados encima. |
| `tokens.json` | Paleta en hex, token `accent`, acento por periodo, roles tipográficos (`typography`), marca (`brand`) y modo export (`export_mode`). |
| `animations.json` | Animaciones por tarjeta (solo efectos factibles en egui). |
| `fonts/` | TTF estáticos de Cormorant Garamond, Cormorant SC y Source Sans 3, con sus licencias OFL. |
| `LICENSES.md` | Origen y licencia de cada asset y reemplazos por licencia. |

## Capas principales

- **Fondo**: `papel_base_mosaico.png` (1024×1024, repetible sin costuras). Se dibuja con `fit: tile` a tamaño nativo.
- **Hojas**: `hoja_crema_*`, `hoja_pergamino_*`, `hoja_marco_portada_02` (marco de la portada, 02). Se estiran al rect (`fit: stretch`), con rotación leve y sombra desplazada.
- **Marcos y máscaras**: `medallon_artista_03` + `mascara_medallon_artista_03`; `mascara_portada_02`; `mascara_perfil`; `mascara_miniatura_top5`.
- **Ornamentos**: `ornamento_fleuron_groenland_06` (cierre), `ornamento_fleuron_groenland_03` (extra), `ornamento_rosa_vientos` (laptop 09 y 10), `sello_timbre` + `sello_rayos`, `filigrana_corno` (marca de agua).
- **Ilustraciones**: `vinyl_ejes`, `vinyl_simple`, `vinyl_artista`, `vinyl_2025`, `cassette`, `cassette_mixtape`, `cassette_mixtape_sepia`, `monocordio`, `pentagrama`, `anillo_ocre` (+ `anillo_mascara`), `flecha`, y las láminas `lamina_petrucci_pentagrama`, `lamina_leonardo_anatomia`, `lamina_leonardo_viola_organista`.
- **Capas de acento**: los archivos `*_accent.png` son máscaras blancas con el alfa de las partes que cambian de color según el periodo. Se dibujan encima de su capa base teñidas con `accent`.

## Cómo se compone una tarjeta

1. Elegir la orientación: `portrait` si la ventana es más alta que ancha, `landscape` si no. El lienzo se escala de forma uniforme para caber en la ventana y se centra (letterbox con el mismo papel en mosaico).
2. Resolver el periodo (ver abajo) y con él el color `accent` y los textos `period.*`.
3. Recorrer `elements` ordenados por `z` (a igual `z`, el orden del arreglo):
   - `image`: cargar `layer`, aplicar `fit`, `rotation_deg`, `opacity` y `shadow`; si tiene `accent_layer`, dibujar esa máscara teñida con `accent`; si tiene `tint`, teñir la máscara con ese token; respetar `visible_when`.
   - `photo_slot`: cargar la imagen del `slot`, recortarla en modo `cover` al rect, multiplicar su alfa por el de `mask` (escalada al rect) y dibujar `border` / `frame_ring` si los hay. Si falta la imagen, usar `fallback`.
   - `shape` / `line`: primitivas de egui con el color del token.
   - `text`: fuente = `family` + `style` + `weight` (tabla en `tokens.json` → `fonts`), tamaño `size_px`, tracking `tracking_em × size_px`, alineación según el rect. Reemplazar el texto `placeholder` por el dato real (`binding` si existe). Los saltos de línea vienen como `\n`.
4. Aplicar `animations.json` sobre los mismos ids.

### Slots de fotos

| Slot | Tarjeta | Elemento | Máscara | Forma |
|---|---|---|---|---|
| Portada de la canción top | 02 | `cover_photo` | `mascara_portada_02` | rectángulo redondeado r=6, dentro de `cover_frame_sheet` |
| Artista top | 03 | `artist_photo` | `mascara_medallon_artista_03` | círculo, dentro de `artist_medallion_frame` |
| Artista en la etiqueta del vinilo (opcional) | 03 | `artist_label_photo` | `mascara_perfil` | círculo |
| Top 5 | 04 | `top5_thumb_1..5` | `mascara_miniatura_top5` | rectángulo redondeado r=4 |
| Portadas de playlists (opcional) | 09 | `playlist_1..3_cover` | `mascara_miniatura_top5` | rectángulo redondeado r=4 |
| **Perfil del usuario** | **10 (cierre)** | `user_profile_photo` + `user_profile_name` | `mascara_perfil` | círculo con aro de tinta |

**Perfil del usuario**: se agregó en la 10, el cierre (colofón), porque es donde el Wrapped se despide de la persona ("Gracias por escuchar, Miguel.") y firma con el sello. En portrait va abajo a la derecha, entre el sello y el pie, con el nombre encima; en landscape va a la derecha del agradecimiento, con el nombre debajo. Si no hay foto, dibujar un círculo crema con la inicial del nombre (Cormorant Garamond).

### Ajustes respecto de la propuesta

- Laptop 09: se agregó `ornament_compass` abajo a la izquierda para llenar el espacio vacío.
- Laptop 10: se agregó `ornament_compass` abajo a la derecha del bloque central.

## Periodos

`tokens.json` → `periods` define cuatro periodos. Cada uno cambia:

| Periodo | Acento | Edición | Numeral del sello | Encabezado (ejemplo) | r.p.m. | Rayos del sello |
|---|---|---|---|---|---|---|
| `semana` | lapislázuli `#2A4B7C` | folio | I | recap semanal · 7–13 dic | 45 | no |
| `mes` | ocre `#B8860B` | cuaderno | II | recap mensual · noviembre | 45 | no |
| `medio_anio` | sanguina `#9E3B2B` | libro | III | wrapped · 2.º semestre | 33⅓ | no |
| `anio` | sanguina `#9E3B2B` | códice | IV | wrapped anual · mmxxvi | 33⅓ | sí (ocre) |

- Todo elemento con `color: "accent"`, `accent_color: "accent"` o `tint: "accent"` usa el acento del periodo. Los detalles que en la propuesta son siempre sanguina llevan `color: "sanguine"`.
- Los textos con `binding: "period.head"` toman `head`; `period.rpm` toma `rpm`; `seal_numeral` toma `numeral`; el `ring_text` del sello toma `stamp`.
- `seal_rays` tiene `visible_when: "period == 'anio'"`.
- Los layouts se midieron sobre la edición anual; los textos de ejemplo son de esa edición.

## Notas para egui

- Las fuentes son estáticas; cargar cada archivo como una familia aparte.
- Cormorant Garamond y Cormorant SC no traen el glifo `⅓`. Source Sans 3 sí lo trae: para "33⅓" usar ese glifo de Source Sans 3 como respaldo, o escribir "33 1/3".
- `ring_text` (texto curvo en la etiqueta del vinilo y en el sello) no viene en las capas y egui no dibuja texto sobre curva: omitirlo o pre-renderizarlo como textura.
- Las sombras de las hojas son desplazadas y nítidas (`blur: 0`); no hace falta desenfoque.
- El isotipo oficial de MIMUSIC («Pulso Mi») está en `layers/logo_mimusic.png`, en monocromo tinta, y se usa en `header_logo` y `footer_logo`. El wordmark `MIMUSIC` sigue siendo texto en Cormorant SC.

## v2 · ajustes móviles (aprobados)

Aplicados sobre todo en portrait 1080×1920; landscape conserva su composición, con la misma cabecera y pie de marca.

**Cabecera, marca y pie**
- La cabecera sube de y=52 a y≈24 en portrait (30 px). No se pudo subir los 66–88 px pedidos: la cabecera de la v1 ya estaba a 52 px del borde y habría quedado fuera del lienzo. El margen superior queda en ~22 px.
- `header_logo`: isotipo oficial MIMUSIC de 64 px a la izquierda del wordmark, que pasa a 52 px.
- `header_period` pasa a Source Sans 3 SemiBold 34 px, sepia, en mayúsculas, como etiqueta de edición.
- Se quitó `footer_share` (`COMPARTIR ↗`) de las 10 tarjetas y de las dos orientaciones. El pie queda con `footer_folio` a la izquierda y `footer_logo` + `footer_brand` (`MIMUSIC · WRAPPED`) a la derecha.
- Modo export/Stories: ver `tokens.json` → `export_mode` y `layouts/schema.md`.

**Jerarquía y limpieza**
- 01 portrait: la hoja crema con el total sube al centro visual (y=780). El vinilo baja a 540 px (50 % del ancho), opacidad 0.6, en sepia (`vinyl_ejes_sepia`), y queda parcialmente detrás de la hoja. El sello se achica 15 % y pasa a la esquina superior derecha de la hoja, hacia el margen, lejos de la fila de reproducciones. La notita de días queda debajo de la hoja.
- 02 portrait: valores de la tabla a Cormorant Garamond SemiBold 58 px.
- 06 y 07: láminas de Leonardo con alfa reforzado y opacidad 0.75, en sepia la de la 07.
- Portrait: se quitaron las notas editoriales pequeñas (`fig_note`, `detail_note`, `plate_caption`, `footer_note`, `bar_note`, `margin_note`), la filigrana de fondo, las letras de ejes y `r = 6 pulg.`, y los títulos escritos en las etiquetas de los cassettes de la 09.

**Tipografía**
- Piso de 33 px en portrait. Micro-etiquetas en Source Sans 3 SemiBold 34 px sepia. Encabezados de sección a 38 px. Pie a 35 px. Roles en `tokens.json` → `typography`.
- Los textos héroe llevan `autoshrink`.

**Capas nuevas o ajustadas**: `logo_mimusic.png` (nueva), `vinyl_ejes_sepia.png` (nueva, solo 01 portrait), `lamina_leonardo_viola_organista.png` y `lamina_leonardo_anatomia.png` (alfa reforzado).
