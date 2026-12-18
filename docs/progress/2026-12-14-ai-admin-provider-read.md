Added the AI provider connections task to the Unified Admin workspace.
It reads saved provider names from the existing staff endpoint with a
separate session-bound permission. Provider configuration and credentials
remain in the AI service. The default launch shows an unavailable state
until the shared Auth host supplies the reader.
