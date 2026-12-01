from itsdangerous.seeded import tier


def test_zero():
    assert tier(0) == 1


def test_high_is_positive():
    assert tier(120) > 0


def test_mid_without_assertion():
    tier(50)
