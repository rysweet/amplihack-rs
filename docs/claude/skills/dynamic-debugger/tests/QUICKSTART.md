# Test Suite Quick Start Guide

From the repository root, run the shipped smoke test.

```bash
bash amplifier-bundle/skills/dynamic-debugger/tests/test_e2e.sh
```

Check the output for missing configurations or shell syntax errors.
For server startup, breakpoints, stepping and cleanup, follow the
[MCP testing guide](MCP_TESTING.md).

## Optional Python test suite

The commands below apply to a separate test harness with the Python
modules and fixtures described in [the test guide](README.md).
Run them from that harness's tests directory.

### Install dependencies

```bash
uv pip install pytest pytest-cov pytest-mock pytest-timeout coverage psutil
```

Or using requirements file:

```bash
pip install -r requirements-test.txt
```

### Run Everything

```bash
pytest
```

### Run Specific Test Files

```bash
# Language detection
pytest test_language_detection.py

# Config generation
pytest test_config_generation.py

# Integration tests
pytest test_integration.py
```

### Run E2E Tests (Shell)

```bash
# Requires: bash, jq
./test_e2e.sh
```

### View coverage

```bash
# Generate HTML coverage report
pytest --cov=../scripts --cov-report=html

# Open in browser
open htmlcov/index.html  # macOS
xdg-open htmlcov/index.html  # Linux
```

## Common Commands

```bash
# Verbose output
pytest -v

# Stop on first failure
pytest -x

# Run specific test
pytest test_language_detection.py::TestManifestDetection::test_detect_python_from_requirements_txt

# Run tests matching pattern
pytest -k "python"

# Show test durations
pytest --durations=10

# Run without coverage (faster)
pytest --no-cov
```

## Quick Troubleshooting

### "No module named pytest"

```bash
uv pip install pytest pytest-cov pytest-mock
```

### "jq: command not found" (for E2E tests)

```bash
# macOS
brew install jq

# Ubuntu/Debian
sudo apt-get install jq
```

### "Permission denied: test_e2e.sh"

```bash
chmod +x test_e2e.sh
```

## Test Structure

```
tests/
├── conftest.py              # Test fixtures
├── pytest.ini               # Configuration
├── requirements-test.txt    # Dependencies
├── test_*.py                # Python test files
├── test_e2e.sh              # Shell E2E tests
├── README.md                # Full documentation
└── QUICKSTART.md            # This file
```

## What Gets Tested

**Unit Tests (60%)**

- ✅ Manifest file detection (Python, JS, Go, Rust, C++)
- ✅ File extension analysis
- ✅ Configuration template loading
- ✅ Variable substitution
- ✅ Configuration validation
- ✅ Edge cases and error handling

**Integration Tests (30%)**

- ✅ Full workflows (detect → config → validate)
- ✅ Multi-language projects
- ✅ Server lifecycle
- ✅ Error recovery
- ✅ Configuration persistence

**E2E Tests (10%)**

- ✅ Complete Python debugging session
- ✅ Multi-language detection
- ✅ Error recovery and retry

## Next Steps

1. **Run tests**: `pytest`
2. **Check coverage**: `pytest --cov=../scripts --cov-report=html`
3. **Read full docs**: See `README.md`
4. **Add new tests**: Use templates in `README.md`

## Need Help?

- Full documentation: `README.md`
- Review failures, skips and coverage in the test output.
- Pytest docs: https://docs.pytest.org
- Coverage docs: https://coverage.readthedocs.io
