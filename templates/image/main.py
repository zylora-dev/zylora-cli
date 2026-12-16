import base64
import io

import torch
from diffusers import AutoPipelineForText2Image

# Loaded once per GPU, during the cold start.
PIPE = AutoPipelineForText2Image.from_pretrained(
    "{{model}}", torch_dtype=torch.float16, variant="fp16", use_safetensors=True
).to("cuda")


def _side(value: int) -> int:
    """Image sides must be multiples of 8 that fit comfortably in memory."""
    return max(512, min(int(value), 1536)) // 8 * 8


def handler(
    prompt: str,
    negative_prompt: str | None = None,
    steps: int = 25,
    width: int = 1024,
    height: int = 1024,
    seed: int | None = None,
) -> dict:
    generator = None if seed is None else torch.Generator("cuda").manual_seed(int(seed))
    image = PIPE(
        prompt=prompt,
        negative_prompt=negative_prompt,
        num_inference_steps=max(1, min(int(steps), 50)),
        width=_side(width),
        height=_side(height),
        generator=generator,
    ).images[0]
    buffer = io.BytesIO()
    image.save(buffer, format="JPEG", quality=92)
    return {
        "image_base64": base64.b64encode(buffer.getvalue()).decode(),
        "format": "jpeg",
        "width": image.width,
        "height": image.height,
    }
