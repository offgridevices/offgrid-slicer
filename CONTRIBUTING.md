# Contributing to OffGrid Slicer

## People and AI agents use the app one-to-one

Every feature a person can use with the mouse and keyboard, an AI agent
can also use, through the app's agent connection (`apps/offgrid-slicer/src/agent/`,
described in `docs/agents.md`). The two always stay one-to-one: a feature
is not finished until both work.

An agent must be able to, as a person can:

- change every setting, in every window and panel;
- read every error and warning (the problems card, and its copyable
  report);
- see what is on each build plate: models, supports, slices;
- zoom, turn and move the view;
- click, drag, type and press keys anywhere a person can;
- get a picture of the 3-D view, to see the model on the plate and how
  it is oriented.

When you add or change a feature:

- name every control (the test `every_control_has_a_name` fails on an
  unnamed or doubly named control);
- add an agent tool where a direct command is clearer than clicking;
- update `docs/agents.md`;
- test the feature both ways: by mouse/keyboard in the UI harness, and
  through the agent tools (`h.agent_ok`).

Before a change goes in, `make check` (formatting, clippy and every test)
must pass.
