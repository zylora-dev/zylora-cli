# {{project}}

llama.cpp server running `{{hf_file}}` from `{{hf_repo}}`. Needs the Hacker plan or higher.

```sh
zy deploy
zy invoke {{function}} --input '{"messages":[{"role":"user","content":"Say hello"}]}'
```

The first request after idle time starts a GPU and downloads the model, so it is much slower
than later ones.
