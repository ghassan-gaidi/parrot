from itsdangerous.seeded import tier


def test_negative():
    assert tier(-1) == 0


def test_zero():
    assert tier(0) == 1


def test_just_below_mid():
    assert tier(49) == 1


def test_mid():
    assert tier(50) == 5


def test_just_below_high():
    assert tier(99) == 5


def test_high():
    assert tier(100) == 10
