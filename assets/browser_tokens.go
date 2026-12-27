// Package assets embeds the browser design tokens for Go consumers.
package assets

import _ "embed"

//go:embed browser-tokens.css
var BrowserTokens string
