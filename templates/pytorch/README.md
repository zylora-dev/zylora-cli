# PyTorch on a GPU

A starting point for your own PyTorch code. `main.py` reports which GPU ran the request and times a
half-precision matrix multiply, so you can see the GPU and PyTorch build before you add your model.

## Use it

```bash
zy init --template pytorch --name my-torch
zy deploy
zy invoke my-torch --data '{"size": 4096}'
```

Choose the PyTorch release with `--set torch_version=2.7.1`. Each wheel carries its own CUDA runtime, so you
do not pick a CUDA version separately; the GPU driver only has to be new enough, which it is on every GPU we offer.

Add more packages to `requirements.txt` and put your code in `handler`.
