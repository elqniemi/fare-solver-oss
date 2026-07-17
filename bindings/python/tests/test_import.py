import fare_solver


def test_engine_version() -> None:
    assert fare_solver.engine_version() == "0.1.0"

