export function debit(balance: number, price: number): number {
    return balance >= price ? balance - price : -1;
}
