       IDENTIFICATION DIVISION.
       PROGRAM-ID. COBRAND-00000042-22.
      *> crustsmith seed=42
       ENVIRONMENT DIVISION.
       INPUT-OUTPUT SECTION.
       FILE-CONTROL.
           SELECT WS-FIL-RHM92 ASSIGN TO "COBRAND-00000042-22.DAT".
           SELECT WS-SRT-CPH76 ASSIGN TO "COBRAND-00000042-22S.SRT".
           SELECT WS-SIN-SGB72 ASSIGN TO "COBRAND-00000042-22IN.DAT".
           SELECT WS-SOU-WGP21 ASSIGN TO "COBRAND-00000042-22OUT.DAT".
       DATA DIVISION.
       FILE SECTION.
       FD WS-FIL-RHM92.
       01 WS-REC-ZYE74 PIC X(21).
       SD WS-SRT-CPH76.
       01 WS-SRCD-FHP85 PIC X(20).
       FD WS-SIN-SGB72.
       01 WS-SRIN-MYQ78 PIC X(20).
       FD WS-SOU-WGP21.
       01 WS-SROUT-MTL12 PIC X(20).
       WORKING-STORAGE SECTION.
            01 WS-NUM-FPW64 PIC 99999 VALUE 58678.
            01 WS-NUM-WRD48 PIC 9(5) VALUE 30541.
            01 WS-NUM-VNV22 PIC S9(4) VALUE -9781.
            01 WS-NUM-WMM97 PIC 999 VALUE 602.
            01 WS-NUM-PEN40 PIC 9(3) VALUE 440.
            01 WS-CTR-TXS38 PIC 9(5) VALUE 0.
            01 WS-CTR-ABY53 PIC 9(5) VALUE 0.
            01 WS-TXT-RRV22 PIC X(8) VALUE "NAME".
            01 WS-TXT-PKK60 PIC X(5) VALUE "NAME".
            01 WS-TXT-CLA98 PIC X(15) VALUE "PAYMENT".
            01 WS-TXT-QXL25 PIC X(5) VALUE "BALAN".
            01 WS-GRP-ZPW24.
               05 WS-ARR-YUU81-ITEM PIC S9(7) OCCURS 10 TIMES.
            01 WS-SUB-ZKZ39 PIC 9(3) VALUE 0.
            01 WS-EOF-MDN63 PIC 9 VALUE 0.
       PROCEDURE DIVISION.
            MOVE 478 TO WS-NUM-PEN40.
            PERFORM UNTIL WS-CTR-TXS38 > 8
                SUBTRACT 2564 FROM WS-NUM-FPW64
                EVALUATE WS-NUM-PEN40
                    WHEN 3225
                        DISPLAY "DETAIL"
                    WHEN 14
                        SUBTRACT 6477 FROM WS-NUM-WMM97 GIVING
                                WS-NUM-WRD48
                    WHEN 1532
                        SUBTRACT WS-NUM-VNV22 FROM WS-NUM-VNV22
                    WHEN OTHER
                        MOVE WS-TXT-QXL25 TO WS-TXT-PKK60
                END-EVALUATE
                ADD 1 TO WS-CTR-TXS38
            END-PERFORM
            UNSTRING WS-TXT-RRV22 DELIMITED BY ALL "R"
                   INTO WS-TXT-PKK60 WS-TXT-RRV22
            END-UNSTRING
            COMPUTE WS-NUM-PEN40 = (WS-NUM-VNV22 / 78).
            IF WS-NUM-FPW64 < 134
                INSPECT WS-TXT-PKK60 TALLYING WS-NUM-FPW64 FOR ALL "B"
                DISPLAY 55
                STRING WS-TXT-PKK60 DELIMITED BY SIZE
                       "AMOUNT" DELIMITED BY SIZE
                       INTO WS-TXT-PKK60
                END-STRING
                ELSE
                MOVE "TAX" TO WS-TXT-RRV22
            END-IF
            PERFORM VARYING WS-SUB-ZKZ39 FROM 1 BY 1 UNTIL WS-SUB-ZKZ39
                    > 10
                IF WS-NUM-WRD48 >= WS-NUM-WRD48 AND WS-TXT-QXL25 =
                        "LINE"
                    DISPLAY WS-TXT-CLA98
                    EVALUATE WS-CTR-TXS38
                        WHEN 775
                            DISPLAY 70
                        WHEN 1
                            DISPLAY WS-NUM-WRD48
                        WHEN OTHER
                            MOVE 60617 TO WS-NUM-FPW64
                    END-EVALUATE
                    ELSE
                    PERFORM P02-LOGIC
                END-IF
                OPEN OUTPUT WS-FIL-RHM92
                MOVE "BATCH" TO WS-REC-ZYE74
                WRITE WS-REC-ZYE74
                CLOSE WS-FIL-RHM92
                OPEN INPUT WS-FIL-RHM92
                MOVE 0 TO WS-EOF-MDN63
                READ WS-FIL-RHM92
                    AT END MOVE 1 TO WS-EOF-MDN63
                END-READ
                IF WS-EOF-MDN63 = 0
                    DISPLAY "REC: " WS-REC-ZYE74
                END-IF
                CLOSE WS-FIL-RHM92
            END-PERFORM
            MOVE WS-TXT-CLA98 TO WS-TXT-QXL25.
            IF WS-CTR-TXS38 >= WS-NUM-VNV22
                COMPUTE WS-NUM-WMM97 = WS-NUM-WRD48 + 274 - 10 / 699
                OPEN OUTPUT WS-SIN-SGB72
                MOVE "RECORD" TO WS-SRIN-MYQ78
                WRITE WS-SRIN-MYQ78
                MOVE "FLAG" TO WS-SRIN-MYQ78
                WRITE WS-SRIN-MYQ78
                MOVE "ORDER" TO WS-SRIN-MYQ78
                WRITE WS-SRIN-MYQ78
                CLOSE WS-SIN-SGB72
                SORT WS-SRT-CPH76 ASCENDING KEY WS-SRCD-FHP85 USING
                        WS-SIN-SGB72 GIVING WS-SOU-WGP21
                DISPLAY WS-TXT-CLA98 WS-NUM-WMM97
            END-IF.
        P01-LOGIC.
            MOVE "NAME" TO WS-TXT-PKK60.
            COMPUTE WS-NUM-FPW64 = 884 + WS-CTR-TXS38 * WS-NUM-WMM97 /
                    3.
            IF WS-TXT-PKK60 = "QTY"
                ADD 572 TO WS-NUM-WRD48 GIVING WS-NUM-WRD48
                INSPECT WS-TXT-PKK60 TALLYING WS-NUM-VNV22 FOR ALL "8"
                SUBTRACT 8739 FROM WS-NUM-FPW64
            END-IF
            PERFORM UNTIL WS-CTR-ABY53 > 9
                EVALUATE WS-CTR-ABY53
                    WHEN 2
                        DISPLAY "PRICE" WS-TXT-RRV22
                    WHEN 8
                        DISPLAY WS-NUM-WRD48 4418
                    WHEN 810
                        MOVE "ACCOU" TO WS-TXT-QXL25
                    WHEN OTHER
                        DISPLAY WS-NUM-WRD48 WS-TXT-RRV22
                END-EVALUATE
                EVALUATE WS-NUM-WMM97
                    WHEN 940
                        MOVE WS-TXT-PKK60 TO WS-TXT-CLA98
                    WHEN 73
                        DIVIDE 5 BY 4 GIVING WS-NUM-WRD48
                    WHEN 4895
                        MOVE 321 TO WS-NUM-WMM97
                    WHEN OTHER
                        DISPLAY WS-CTR-ABY53
                END-EVALUATE
                OPEN OUTPUT WS-FIL-RHM92
                MOVE "AMOUNT" TO WS-REC-ZYE74
                WRITE WS-REC-ZYE74
                CLOSE WS-FIL-RHM92
                OPEN INPUT WS-FIL-RHM92
                MOVE 0 TO WS-EOF-MDN63
                READ WS-FIL-RHM92
                    AT END MOVE 1 TO WS-EOF-MDN63
                END-READ
                IF WS-EOF-MDN63 = 0
                    DISPLAY "REC: " WS-REC-ZYE74
                END-IF
                CLOSE WS-FIL-RHM92
                ADD 1 TO WS-CTR-ABY53
            END-PERFORM.
        P02-LOGIC.
            DIVIDE 59 BY 85 GIVING WS-NUM-WRD48.
            SUBTRACT 302 FROM WS-NUM-WMM97.
        P03-LOGIC.
            IF WS-TXT-PKK60 IS NOT EQUAL TO "AMOUN"
                OPEN OUTPUT WS-FIL-RHM92
                MOVE "PARTS" TO WS-REC-ZYE74
                WRITE WS-REC-ZYE74
                CLOSE WS-FIL-RHM92
                OPEN INPUT WS-FIL-RHM92
                MOVE 0 TO WS-EOF-MDN63
                READ WS-FIL-RHM92
                    AT END MOVE 1 TO WS-EOF-MDN63
                END-READ
                IF WS-EOF-MDN63 = 0
                    DISPLAY "REC: " WS-REC-ZYE74
                END-IF
                CLOSE WS-FIL-RHM92
                ELSE
                PERFORM VARYING WS-SUB-ZKZ39 FROM 1 BY 1 UNTIL
                        WS-SUB-ZKZ39 > 10
                    OPEN OUTPUT WS-FIL-RHM92
                    MOVE "FIELD" TO WS-REC-ZYE74
                    WRITE WS-REC-ZYE74
                    CLOSE WS-FIL-RHM92
                    OPEN INPUT WS-FIL-RHM92
                    MOVE 0 TO WS-EOF-MDN63
                    READ WS-FIL-RHM92
                        AT END MOVE 1 TO WS-EOF-MDN63
                    END-READ
                    IF WS-EOF-MDN63 = 0
                        DISPLAY "REC: " WS-REC-ZYE74
                    END-IF
                    CLOSE WS-FIL-RHM92
                    SUBTRACT 4 FROM WS-NUM-WRD48
                END-PERFORM
                UNSTRING WS-TXT-PKK60 DELIMITED BY SPACE
                       INTO WS-TXT-QXL25 WS-TXT-CLA98 WS-TXT-PKK60
                END-UNSTRING
            END-IF.
        P04-LOGIC.
            COMPUTE WS-NUM-WRD48 = ((WS-CTR-TXS38 + 323) +
                    WS-NUM-FPW64).
            MOVE WS-TXT-QXL25 TO WS-TXT-CLA98.
            DIVIDE 6 BY 94 GIVING WS-NUM-WMM97.
            SUBTRACT WS-NUM-WMM97 FROM WS-NUM-FPW64 GIVING WS-NUM-FPW64.
            OPEN OUTPUT WS-SIN-SGB72.
            MOVE "PARTS" TO WS-SRIN-MYQ78.
            WRITE WS-SRIN-MYQ78.
            MOVE "TAX" TO WS-SRIN-MYQ78.
            WRITE WS-SRIN-MYQ78.
            CLOSE WS-SIN-SGB72.
            SORT WS-SRT-CPH76 ASCENDING KEY WS-SRCD-FHP85 USING
                    WS-SIN-SGB72 GIVING WS-SOU-WGP21.
            STOP RUN.
