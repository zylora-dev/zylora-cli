# {{project}}

Speech to text with faster-whisper, model `{{model}}`.

```sh
zy deploy
zy invoke {{function}} --input '{"audio_url":"https://github.com/openai/whisper/raw/main/tests/jfk.flac"}'
```

Send `audio_base64` instead of `audio_url` for a local file (25 MB at most). The first request
after idle time installs the libraries and downloads the model, so it takes a few minutes.
