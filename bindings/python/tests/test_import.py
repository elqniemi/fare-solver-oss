from importlib.resources import files

import fare_solver


def test_engine_version() -> None:
    assert fare_solver.engine_version() == "0.1.0"


def test_typing_marker_and_stub_are_installed() -> None:
    package_files = files("fare_solver")

    assert package_files.joinpath("py.typed").is_file()
    assert package_files.joinpath("__init__.pyi").is_file()
