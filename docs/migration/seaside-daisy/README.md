# Migrating to 6.0: Seaside Daisy

To upgrade from 5.0.1 to 6.0 ([Seaside Daisy](https://calscape.org/plant/1476/Erigeron-glaucus-%28Seaside-Daisy%29)), follow the sections below for the `imessage-database` APIs you use. If you only run `imessage-exporter`, skip to [command line and exports](queries-and-exports.md#command-line-and-exports).

## Message fields and methods

Check for translations on each message, read location sharing codes, and distinguish between kinds of kept messages. Add five fields to your `Message` literals.

[Read message fields and methods](message-fields.md).

## Announcements and group actions

Handle the new event variants and check `is_unattributed` before naming the actor in a group announcement.

[Read announcements and group actions](events.md).

## Edited and unsent messages

Use `is_edited()` to detect unsent messages without an edit date. Check for a subject even if the sender unsent every part.

[Read edited and unsent messages](edited-and-unsent.md).

## Queries, dependencies, and exports

Select the columns you need, upgrade to `rusqlite` 0.44, and account for changes to the export format in your scripts.

[Read queries, dependencies, and exports](queries-and-exports.md).
