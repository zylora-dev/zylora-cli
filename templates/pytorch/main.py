import time

import torch


def handler(size: int = 4096, repeats: int = 10) -> dict:
    """Report the GPU and time a half-precision matrix multiply. Replace with your own code."""
    if not torch.cuda.is_available():
        return {"cuda": False}
    size = max(256, min(int(size), 8192))
    repeats = max(1, min(int(repeats), 100))
    a = torch.randn(size, size, device="cuda", dtype=torch.float16)
    b = torch.randn(size, size, device="cuda", dtype=torch.float16)
    torch.cuda.synchronize()
    start = time.perf_counter()
    for _ in range(repeats):
        a @ b
    torch.cuda.synchronize()
    seconds = time.perf_counter() - start
    return {
        "cuda": True,
        "torch": torch.__version__,
        "cuda_runtime": torch.version.cuda,
        "gpu": torch.cuda.get_device_name(0),
        "matmul_seconds": round(seconds / repeats, 5),
        "tflops": round(2 * size**3 * repeats / seconds / 1e12, 2),
    }
