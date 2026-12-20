# Graph folded property spacing

Calendar and contact property unfolding now removes exactly one folding
space or tab, preserving any additional whitespace as source content. A
synthetic calendar regression checks the resulting label and physical-line
citation. The existing app-local parser is still awaiting its separate move to
the shared content-line library; this fix does not claim full format support.
