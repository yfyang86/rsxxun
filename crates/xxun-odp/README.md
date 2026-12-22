# xxun-odp

An OpenDocument presentation reader (`.odp`), written here, that fills
DeckCraft's model (`deckcraft-model`): every `draw:page` a slide, its frames
text boxes, pictures (the bytes as the package holds them), shapes with
their fill and line, groups, tables and speaker notes.

It reads `content.xml` and `styles.xml` at the content level. What a slide
does not hold itself is not read — the shapes of its master page, animations
and transitions, charts and other embedded objects (the picture the file
keeps of each is drawn where its format is one PowerPoint 97 pictures have),
gradients — and `import` returns what it left out, in words, for the note.

Namespaces are matched by their prefix as LibreOffice and OpenOffice write
them, not by URI.
