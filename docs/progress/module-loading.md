# Start of Sign and Share

- While the module loads, the page says "Loading Sign…" or "Loading Share…". Only a browser without JavaScript shows the note about JavaScript.
- If the module cannot start, the page says so and has a **Reload** button. A browser without WebAssembly gets its own text.
- The app compresses each module file once, when it starts. The Sign module goes from 6.2 MB to 2.3 MB.
- Each module file has a tag. A browser downloads the file again only after an update.
- Sign and Share start with one script, `services/app/assets/module-boot.js`.
