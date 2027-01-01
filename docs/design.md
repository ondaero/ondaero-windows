# The window's parts

Tasks, Settings and Welcome are drawn from the same parts, in `crates/ondaero-windows/src/win/nav.rs` and
`win/nav/blocks.rs`. What the look is, its colours and sizes are the same as on the web: `docs/design.md` and
`docs/design-tokens.json` of ondaero-web. [design-tokens.json](design-tokens.json) here is a copy of that file, never changed
by itself. The colours are written in `nav::window_colors` and `island_colors`, the sizes, corners, heights and the shadow
at the top of `blocks.rs`; `the_window_keeps_to_the_contract_of_the_apps` fails when they differ from the copy, and the
web's `npm run gate` when the copy differs from the original. A size of words is never a number in a window's code.

The island at the top of the screen and its pages have a look of their own and are not here.

## The catalogue

`packaging/windows/Looks.ps1` draws every part in every state (at rest, under the pointer, pressed, with the keyboard,
waiting, words too long), dark, light and in high contrast, at 100, 125 and 150 %, without a window on the screen. The
pictures are in `target/looks/now`, one for each part, named as below. `win/nav/catalogue.rs` draws them.

It fails when two states of a part look the same, when a part differs from the picture kept of it, and a test fails when
a part is drawn that this page does not name.

## A change of a part, or a new one

1. Look here first: another use of what is there beats a new part.
2. Run `Looks.ps1` before the change: it keeps what it draws for the first time. Run it after: it names every picture
   that changed. Look at each one: was it meant? `Looks.ps1 -Keep` takes the new look as the right one.
3. A new part gets its states in `catalogue.rs` and a section here: when to use it, what not to do, how the keyboard and
   a screen reader get it. Every thing pressed has a name in `spoken_view.rs` or its window.
4. What it lets a person do gets a line in `docs/parity.md` of ondaero-web: there on the web, missing, or not meant.
5. What a person sees differently gets a line in CHANGELOG.md; a colour or size changes in ondaero-web's contract first, with its
   version, and the file is copied here.

The pictures are kept on one computer only: fonts are drawn differently from one to another. Gate.ps1 compares them too.

## Parts

### `parts-buttons`

Drawn by: `capsule`, `push_box`, its width by `capsule_width`.

- Use: one Primary in a dialog or a form, its word says what happens (Add list, Send). Plain for another way on, Quiet for
  one among many or for going back, Danger for the last step before something is gone.
- Not: two Primary side by side; "OK"; Danger for the button that only asks.
- Keyboard and reader: Tab, Enter and Space; the name is its words. One that waits says why beside it.
- Tokens: `solid`, `on-solid`, `line`, `danger`. On the web: Buttons.

### `parts-round`

Drawn by: `button`.

- Use: an action known by its icon alone (⋯, close, fold), with a hint under the pointer.
- Not: an icon that needs guessing; two that look alike side by side.
- Keyboard and reader: a name of its own, as there are no words to read.
- Tokens: `text`, the tints `hover` and twice as much when pressed. On the web: Buttons.

### `parts-choices`

Drawn by: `tick`, `switch`, `lit`.

- Use: a tick for done; a switch for what takes effect at once; a choice for one of a few shown together.
- Not: a switch for what only Save applies; a tick that means "chosen" and not "done" in a list of tasks.
- Keyboard and reader: Space; a reader hears on or off. More than five to choose from: a menu.
- Tokens: `success`, `solid`, `muted`, `accent`. On the web: Choices.

### `parts-fields`

Drawn by: `field_box`.

- Use: its name stands over or before it and stays. What is wrong is said under it, with what to write.
- Not: the grey word inside as the only name; losing what was typed after an error.
- Keyboard and reader: a click or Tab, then typing; the name is read, not the grey word.
- Tokens: `surface`, `line`, `accent`, `danger`, the corner `FIELD_RADIUS`. On the web: Fields.

### `parts-menu`

Drawn by: `menu_row`, `raised`.

- Use: the same rows from ⋯ and from a right click. What deletes is last and red.
- Not: an action found only by a right click or a key; one the person may not do; a menu in a menu.
- Keyboard and reader: arrows, Home, End, the first letter, Enter; Escape goes back to where it was opened.
- Tokens: `raised`, `danger`, the corner `MENU_RADIUS`. On the web: Actions on a task.

### `parts-rail`

Drawn by: `rail_item`, `rail_label`, `capsule_lit`.

- Use: a list or a board and how many tasks are open in it; its ⋯ comes under the pointer and with the focus.
- Not: a count of everything there ever was; an icon before every list; a list that hides another behind it.
- Keyboard and reader: arrows from one to another; the count is read with the name.
- Tokens: `solid`, `on-solid`, `muted`, `accent`. On the web: the rail of the app.

### `parts-island`

Drawn by: `island`, `bar_words`, `person`; where things go by blocks::bar.

- Use: the places of the app, then search, a new task, notifications and the person. In a narrow window only the chosen
  place has words.
- Not: anything that belongs to one page; a second row; another colour than black.
- Keyboard and reader: one stop of Tab, arrows inside it; an icon alone has a hint and a name.
- Tokens: `island` and the words on it. On the web: the island of the app.

### `parts-properties`

Drawn by: `property`, `on_island`.

- Use: what is set on a task, a line each: icon, name, value. What is on black is drawn through `on_island`, never with
  colours of its own.
- Not: a value that looks like words and can be pressed; a second place to set the same.
- Keyboard and reader: the value is the button, read as "Due date: Tomorrow".
- Tokens: `island`, `muted`, `text`. On the web: What is set on a task.

### `parts-surfaces`

Drawn by: `block`, `black`, `raised`, `person`, `tint`, `words`, `icon`.

- Use: a block for what belongs together, black for what is open or live, raised for what lies over the page. Colours by
  their meaning, text by the contract's sizes.
- Not: a block in a block; an edge round every block; a colour or a size written by hand; colour alone to say something.
- Keyboard and reader: in high contrast a surface has an edge, as its colour is the window's own.
- Tokens: all of them. On the web: Colours and text.
