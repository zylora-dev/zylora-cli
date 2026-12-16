# {{project}}

vLLM serving `{{model}}`. Needs the Hacker plan or higher.

```sh
zy deploy
zy invoke {{function}} --input '{"model":"{{model}}","messages":[{"role":"user","content":"Say hello"}]}'
```

The vLLM image is about 10 GB and the model is downloaded on first start, so a cold start
takes minutes. Later requests are much faster while the GPU stays warm.
