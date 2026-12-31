# Responsive editing and selection

The catalogue layout screen exercises mixed field widths, a property row, compact facts and native selects and checkbox groups with local search. Mark a single select with `data-combobox` only when the server already supplies authorised options. The original select carries the submitted ID. The editable input has no name. Entity choices trigger search even with one available result. Fixed options retain the native selector.

Use `details[data-choices]` with a summary containing `[data-count]` and a fieldset with a legend and one labelled checkbox per paragraph. Filtering preserves checked rows and the server enforces limits. The staff shell also enhances the contents of refreshed tool panels. The Assistant Register form continues to resolve explicit IDs without listing matters.

Run `python3 scripts/test-layout.py --blood /path/to/blood-browser --origin http://127.0.0.1:4173` against the development catalogue. The test covers similar names, invalid text, keyboard and pointer selection, preserved filtered values and layout at three widths in both themes. Visual marks remain subject to owner review.
