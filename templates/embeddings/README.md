# {{project}}

Embeddings from `{{model}}`. Needs the Hacker plan or higher.

```sh
zy deploy
zy invoke {{function}} --input '{"input":{"input":["first text","second text"]}}'
```

The outer `input` is the Zylora request envelope and the inner one is the embeddings field. A
body whose only key is `input` is unwrapped before it reaches the server, so both are needed.
