# Integration branch moved to dev

At the operator's direction, `dev` is now the development and integration branch. Feature and fix branches start from `origin/dev` and target `dev`. `main` receives reviewed promotions from `dev`. `AGENTS.md`, `CONTRIBUTING.md` and the Admin and Auth READMEs now say so. The Windows installer and WSL probe workflows still trigger only on `prepare/linchpin-client`. Moving them to `dev` is a separate CI pull request.
