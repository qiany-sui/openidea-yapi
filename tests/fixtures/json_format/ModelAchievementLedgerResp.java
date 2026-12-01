
@Data
public class ModelAchievementLedgerResp {

     @JsonFormat(pattern = "yyyy-MM-dd")
    private LocalDate statDate;
    private List<ModelLedgerItem> models;

    private ModelLedgerItem totalRow;

    @Data
    public static class ModelLedgerItem {

        private Long id;

        private String Name;
    }
}
