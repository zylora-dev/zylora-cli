# Changelog

## 0.3.2 (2026-12-16)

- `zy reservations attach` and `detach`: run a function on reserved GPUs.

## 0.3.1 (2026-12-16)

- New `image` template: image generation with Stable Diffusion XL.

## 0.3.0 (2026-12-16)

- Built-in templates: `zy templates list|show` and `zy init --template` (`hello`, `whisper`, `llama-cpp`, `vllm`, `embeddings`).
- Reserved GPUs: `zy reservations list|create|update|cancel`.

## 0.2.0 (2026-12-16)

- `zy init` defaults to the L4 GPU, which every plan includes.
- Container and Dockerfile modes in `zy init` and `zy deploy`; deploy waits and shows build output.
- `zy doctor`, error codes with hints, and `zy logs` showing real runs.
- `ZYLORA_API_KEY` is accepted for CI.
- No Apple Silicon build: the Intel build runs through Rosetta.

## 0.1.1 (2026-12-15)

- Maintenance release.
