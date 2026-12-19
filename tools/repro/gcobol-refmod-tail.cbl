      *> gcobol 15.2 and 16: MOVE A(off:) TO B, with B as long as A, moves
      *> LENGTH OF A characters starting at the offset, so B ends with
      *> bytes from past the end of A, and B then DISPLAYs with the wrong
      *> length. GnuCOBOL prints [JKLMNO              ] twice; gcobol
      *> prints [JKLMNO07] and then the right value. Found by
      *> crustsmith-diff.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. REFMODTAIL.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 I PIC 99 VALUE 7.
       01 A PIC X(20) VALUE "COUNTABCDEFGHIJKLMNO".
       01 B PIC X(20) VALUE "COUNT".
       PROCEDURE DIVISION.
           MOVE A(15:) TO B
           DISPLAY "[" B "]"
           MOVE A(15:6) TO B
           DISPLAY "[" B "]"
           STOP RUN.
