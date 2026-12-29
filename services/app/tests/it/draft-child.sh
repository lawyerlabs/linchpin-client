#!/bin/sh
# Stands in for the child process of the Draft service when it exports a file. It skips the header (a
# length of four bytes, then `null`) and gives back the document unchanged. The tests of the Draft
# service use the real child.
dd bs=1 count=8 of=/dev/null 2>/dev/null
printf D
exec cat
