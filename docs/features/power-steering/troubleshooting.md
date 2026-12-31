# Power Steering Troubleshooting

Use this guide to diagnose repeated stop messages and missing state.

## Quick Diagnosis

The stop hook counts attempts in `power-steering/session_count` under the
session's state directory. The first stop is allowed. On later attempts the
hook checks for blockers unless the session has completed or Power Steering
is disabled.

## Common Issues

### Issue: Counter Not Incrementing (Infinite Loop)

Check that the session ID stays the same and the state directory is writable.
Look under `runtime/sessions/<session-key>/` in the state root, normally
`~/.amplihack`. An absolute `AMPLIHACK_HOME` with no `..` components takes
precedence unless it points to a Git checkout.

### Issue: State File Corruption

The counter accepts a nonnegative integer or a JSON object such as
`{"value": 2}`. A negative or null counter causes a parse error. The hook
cannot increment the counter until the file is repaired or moved aside.

### Issue: Messages Not Customized

**Symptoms:**

- Generic messages appear instead of context-specific guidance
- Check results not reflected in guidance text
- All messages look identical

**Check the guidance**

- File modification status
- Workflow compliance
- Quality check results

## Manual Recovery

1. Close the affected session so that it cannot write the file during repair.
2. Move only that session's invalid `power-steering/session_count` aside.
   Keep it for diagnosis. Other sessions have their own counters.
3. When the hook runs again for that session, it starts the missing counter
   at zero and writes `{"value":1}` on the first increment.

## Getting Help

If the problem persists, report the output of `amplihack --version`, the
error message and the steps that reproduce it. Remove private paths and
session identifiers before sharing the report.

## Related Documentation

- [Power Steering Overview](./README.md) - What power steering does
- The stop hook allows a session to end if transcript analysis fails.
- [Configuration](./configuration.md) - Customization options
