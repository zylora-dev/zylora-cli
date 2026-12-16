# {{project}}

vLLM serving `{{model}}`. Needs the Hacker plan or higher.

```sh
zy deploy
zy invoke {{function}} --input '{"model":"{{model}}","messages":[{"role":"user","content":"Say hello"}]}'
```

The vLLM image is about 12 GB and the model is downloaded on first start, so a cold start
takes minutes. A start that takes more than 10 minutes fails, so check the size of a larger
model before switching to it. Later requests are much faster while the GPU stays warm.
