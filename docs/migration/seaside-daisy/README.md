# Migrating to 6.0: Seaside Daisy

[Seaside Daisy](https://calscape.org/plant/1476/Erigeron-glaucus-%28Seaside-Daisy%29) is the 6.0 release of iMessage Exporter. This guide covers the changes from 5.0.1. Most of it is for callers of `imessage-database`; if you only run `imessage-exporter`, read [queries, dependencies, and exports](queries-and-exports.md#command-line-and-exports).

## Message fields and methods

Replace the translation cache, the shared-location booleans, and the kept-message check, and add the new fields to `Message` literals.

[Read message fields and methods](message-fields.md).

## Announcements and group actions

Add match arms for the new events, and check whether an event has an actor before naming one.

[Read announcements and group actions](events.md).

## Edited and unsent messages

Update code that finds unsent messages by their edit date, or that treats a fully unsent message as having nothing to display.

[Read edited and unsent messages](edited-and-unsent.md).

## Queries, dependencies, and exports

Select the columns behind the new fields, move to `rusqlite` 0.44, and update automation that reads exported text.

[Read queries, dependencies, and exports](queries-and-exports.md).
