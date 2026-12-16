# {{project}}

Image generation with `{{model}}`.

```sh
zy deploy
zy invoke {{function}} --input '{"prompt":"a lighthouse at dusk, oil painting"}'
```

The result holds the picture as base64 JPEG in `image_base64`. Optional inputs: `negative_prompt`, `steps` (1-50), `width`,
`height` (512-1536) and `seed`. The first request after idle time installs the libraries and downloads the model, so it takes
several minutes.

Check the model's licence before using its images commercially.
