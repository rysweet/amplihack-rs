### Isolate recipe test environments

Tests that resolve bundles or start recipe runners clear inherited run variables
before setting their fixture values. Regression checks cover a missing bundle,
an exited parent run and unusable recovery inputs. Real runs still reject an
invalid bundle selection. Fixes [#3826](https://github.com/rysweet/amplihack-rs/issues/3826).
