"""Seeded static corpus. `weak_*` is expected to be reported; `strong_*` is not."""

from unittest.mock import patch

import pytest

from itsdangerous import seeded
from itsdangerous.seeded import classify, parse, subtotal


def assert_equal(actual, expected):
    assert actual == expected


def assertIsPositive(value):
    assert value > 0


def test_weak_par001_call_only():
    subtotal(2, 3)


def test_weak_par001_call_only_two():
    classify(1)


def test_weak_par001_raises_only():
    with pytest.raises(ValueError):
        parse("")


def test_weak_par002_is_not_none():
    assert subtotal(2, 3) is not None


def test_weak_par002_truthy():
    result = parse("abc")
    assert result


def test_weak_par002_len():
    assert len(classify(1)) >= 0


def test_weak_par003_patch_string():
    with patch("itsdangerous.seeded.subtotal", return_value=6):
        assert subtotal(2, 3) == 6


def test_weak_par003_patch_object():
    with patch.object(seeded, "classify", return_value="mocked"):
        assert classify(1) == "mocked"


def test_weak_par004_mirror():
    price, qty = 2, 3
    assert subtotal(price, qty) == price * qty


def test_weak_par005_snapshot(snapshot):
    snapshot.assert_match(str(subtotal(2, 3)))


def test_strong_equality():
    assert subtotal(2, 3) == 6


def test_strong_raises_with_message():
    with pytest.raises(ValueError, match="empty"):
        parse("")


def test_strong_regex_raises():
    with pytest.raises(ValueError, match=r"emp.*"):
        parse("")


def test_strong_helper_assertion():
    assert_equal(subtotal(2, 3), 6)


def test_strong_helper_camel_case():
    assertIsPositive(subtotal(2, 3))


def test_strong_truthy_plus_equality():
    result = subtotal(2, 3)
    assert result
    assert result == 6


def test_strong_mock_other_symbol():
    with patch("itsdangerous.encoding.base64_encode", return_value="x"):
        assert subtotal(2, 3) == 6


def test_strong_general_string_check():
    assert classify(1).startswith("non")


def test_strong_isinstance():
    assert isinstance(parse("abc"), int)


def test_strong_error_message_state():
    with pytest.raises(ValueError) as exc:
        parse("")
    assert str(exc.value) == "empty"
