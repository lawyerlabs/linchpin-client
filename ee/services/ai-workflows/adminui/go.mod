module github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows/adminui

go 1.26.12

require (
	github.com/OpenRouterTeam/go-sdk v0.9.198
	github.com/fxamacker/cbor/v2 v2.9.4
	github.com/go-webauthn/webauthn v0.18.2
	github.com/lawyerlabs/linchpin-client/assets v0.0.0
	golang.org/x/sys v0.48.0
)

require (
	github.com/go-viper/mapstructure/v2 v2.5.0 // indirect
	github.com/go-webauthn/x v0.3.1 // indirect
	github.com/golang-jwt/jwt/v5 v5.3.1 // indirect
	github.com/google/go-tpm v0.9.8 // indirect
	github.com/google/uuid v1.6.0 // indirect
	github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows v0.0.0
	github.com/philhofer/fwd v1.2.0 // indirect
	github.com/spyzhov/ajson v0.9.6 // indirect
	github.com/tinylib/msgp v1.6.4 // indirect
	github.com/x448/float16 v0.8.4 // indirect
	golang.org/x/crypto v0.57.0 // indirect
)

replace github.com/lawyerlabs/linchpin-client/ee/services/ai-workflows => ..

replace github.com/lawyerlabs/linchpin-client/assets => ../../../../assets
