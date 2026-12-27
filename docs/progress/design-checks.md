# Design checks (stage 6 of the component catalog)

The tests in `services/app/src/router/catalog/rules.rs` run in the existing CI job of the app. No workflow changed. A
pull request fails when it:

- writes a `<button>` in a page of the app, or a button without a shared look in a page file, a script or a module;
- writes a colour value in the style sheet or a script. Paper and the fields on it are the exception;
- adds a class to the style sheet that is not in the catalog, or leaves an old class in the catalog;
- changes the look of a part and does not change `services/app/approved-look.txt`.

`approved-look.txt` has one line for each part, so the change shows which parts look different. A test cannot know who
approved a look. The person who reviews the pull request must check that.

The checks found one fault: the menu of Draft had its own shadow colour. It now uses the shared shadow.
