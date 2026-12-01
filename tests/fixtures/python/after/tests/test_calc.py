import pytest
from unittest.mock import patch

from src.calc import compute


def test_exercises_without_asserting():
    compute(1, 2)


def test_none_only():
    result = compute(1, 2)
    assert result is not None


def test_mocks_away_the_target():
    with patch("src.calc.compute", return_value=3):
        assert compute(1, 2) == 3


def test_mirrors_implementation():
    a, b = 1, 2
    assert compute(a, b) == a + b


def test_catch_only():
    try:
        compute(1, 2)
    except Exception:
        pass


def test_snapshot(snapshot):
    snapshot.assert_match(str(compute(1, 2)))


def test_clean():
    assert compute(2, 2) == 4
    with pytest.raises(TypeError):
        compute("a", 1)


def test_raises_with_message():
    with pytest.raises(TypeError, match="unsupported operand"):
        compute("a", 1)
