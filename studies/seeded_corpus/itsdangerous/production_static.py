def subtotal(price: int, qty: int) -> int:
    return price * qty


def classify(value: int) -> str:
    if value < 0:
        return "negative"
    return "non-negative"


def parse(value: str) -> int:
    if value == "":
        raise ValueError("empty")
    return len(value)
