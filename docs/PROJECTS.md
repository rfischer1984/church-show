# Older projects (.finn)

Early versions of Church Show could save the whole workspace as a `.finn` project. You no longer make projects.
Services, presentations and media are kept in the library and save by themselves.

- Church Show still opens a `.finn` file from an older version. Drop it on the window, or open it from Finder or File
  Explorer.
- While a project is open, the File menu has **Save Project…** and **Close Project**. The rest of the time they aren't
  there.
- To give someone one presentation, use **File → Export Presentation…**. It makes a `.bcog` file they can import. See
  [BCOG.md](BCOG.md).

For development, `OPENPRESENTER_DATA_DIR` selects a separate settings and data folder, so a test copy doesn't change your
own settings.
