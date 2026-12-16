# Esquema de layouts (`NN-nombre.json`)

Un archivo por tarjeta. Coordenadas en **px**, origen arriba-izquierda, eje Y hacia abajo. Las medidas salen del HTML aprobado de la propuesta.

```
{ schema_version, card, slug, units: "px", origin: "top-left", source,
  portrait:  { width: 1080, height: 1920, elements: [...] },
  landscape: { width: 1920, height: 1080, elements: [...] } }
```

## Campos comunes de cada elemento

| Campo | Descripción |
|---|---|
| `id` | Identificador único dentro de la orientación. `animations.json` se refiere a estos ids. |
| `type` | `image`, `text`, `photo_slot`, `shape` o `line`. |
| `rect` | `{x, y, w, h}` en px. Para `line` es la caja envolvente; si la línea es diagonal trae además `from` y `to`. |
| `z` | Orden de pintado (menor = atrás). A igual `z`, vale el orden del arreglo. |
| `color` | Token de `tokens.json` (`ink`, `sepia`, `accent`, …). `accent` se resuelve según el periodo. |
| `opacity` | Opcional, 0–1 (por defecto 1). |
| `note` | Opcional, aclaración para quien implementa. |

## Por tipo

**`image`**
- `layer`: ruta PNG relativa al kit (`layers/...`).
- `fit`: `stretch` (escalar al rect, aunque cambie la proporción; hojas de papel), `tile` (repetir en mosaico; solo el fondo), `contain` (escalar conservando proporción y centrar), o ausente = escalar al rect conservando la proporción del recorte.
- `accent_layer` + `accent_color: "accent"`: máscara blanca que se dibuja encima de `layer`, teñida con el acento del periodo.
- `tint`: la capa es una máscara blanca que se tiñe con ese token (p. ej. `sello_timbre` → `accent`, `flecha` → `sanguine`).
- `rotation_deg`: rotación alrededor del centro del rect (hojas levemente torcidas).
- `shadow`: `{dx, dy, blur: 0, color, opacity}`, sombra desplazada y nítida de la silueta (sin desenfoque).
- `role`: `paper_sheet`, `watermark`, etc. (informativo).
- `visible_when`: condición, p. ej. `period == 'anio'` (rayos del sello).
- `ring_text`: texto curvo decorativo que **no** viene quemado en la capa. egui no dibuja texto sobre curva: se puede omitir o pre-renderizar como textura.
- `binding`: dato dinámico asociado.

**`text`**
- `text`: texto de ejemplo. `placeholder: true` indica que es un valor de muestra y se reemplaza por el dato real.
- `font`: `{family, style: normal|italic, size_px, weight, align: left|center|right, tracking_em, line_height?, case?}`.
  - `tracking_em`: espaciado entre letras en em (px = `tracking_em * size_px`).
  - `line_height`: múltiplo de `size_px` para textos de varias líneas (`\n` dentro de `text`).
  - `case: lowercase_smallcaps`: el texto viene en minúsculas y se compone con Cormorant SC (versalitas).
- El rect es la caja del texto medido. Con `align: right` el ancla es el borde derecho; con `center`, el centro.
- `underline: true` y `rotation_deg` son opcionales.
- `binding`: clave del dato (p. ej. `period.head`, `period.rpm`, `user.name`).

**`photo_slot`**
- `slot`: nombre del dato de imagen (`cover`, `artist`, `user_profile`, `top5_cover_1..5`, `playlist_cover_1..3`).
- `mask`: PNG blanco sobre alfa; se escala al rect y su alfa multiplica el de la foto.
- `shape`: `circle` o `rounded_rect` (con `corner_radius_px`). `fit: cover` = recortar la foto para llenar el rect.
- `border` / `frame_ring`: borde o aro alrededor (`{color, width_px, gap_px?}`). `frame`: id del elemento que hace de marco.
- `optional: true`: se puede omitir si no hay imagen. `fallback`: qué mostrar si falta.

**`shape`**: `shape` (`rect`, `circle`; si falta, es `rect`). Las marcas de progreso (`progress_tick_NN`) y los divisores finos son `shape` rectangulares, `fill` (token, `hatch` = rayado del color, o `null`), `stroke`, `stroke_width_px`.

**`line`**: `stroke` (`solid`, `dotted`, `dashed`), `stroke_width_px`, `from`/`to` si es diagonal.

## Vistas previas
`NN-nombre-preview.png` muestra portrait (izquierda) y landscape (derecha) compuestos con las capas, con los rectángulos encima: azul = image, rojo = text, verde = photo_slot, naranja = shape, violeta = line.
