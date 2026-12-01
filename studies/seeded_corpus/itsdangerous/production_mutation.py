def tier(amount: int) -> int:
    if amount < 0:
        return 0
    if amount >= 100:
        return 10
    if amount >= 50:
        return 5
    return 1
