# speedyspec-transport-live

JSON-RPC 2.0 over the admin routes. The server relays each live client message as an ordinary `POST /live`; this
crate decodes that frame, resolves every call to an admin route and answers with the routes' own responses.
