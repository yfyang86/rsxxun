# SVG fixtures

`shapes-text.svg` (and the same file compressed, `.svgz`), `cjk.svg` and
`outside-picture.svg` are xxun's own.

`refers-to-itself.svg` and `gradient-loop.svg` are from the resvg test
suite (https://github.com/linebender/resvg, `crates/resvg/tests/tests/`:
`masking/clipPath/recursive-indirect-on-self.svg` and
`paint-servers/linearGradient/recursive-xlink-href-into-loop.svg`),
licensed Apache-2.0 OR MIT. The first overflows the stack of the SVG
reader xxun uses (usvg 0.47), the second never ends: they are here so
that each fails alone, with a reason.
